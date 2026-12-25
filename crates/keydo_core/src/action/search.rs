use ahash::AHashMap;
use snafu::ResultExt;
use snafu::Snafu;
use tantivy::Index;
use tantivy::ReloadPolicy;
use tantivy::Term;
use tantivy::collector::TopDocs;
use tantivy::doc;
use tantivy::query::BoostQuery;
use tantivy::query::DisjunctionMaxQuery;
use tantivy::query::FuzzyTermQuery;
use tantivy::query::Query;
use tantivy::schema::FAST;
use tantivy::schema::Field;
use tantivy::schema::IndexRecordOption;
use tantivy::schema::STORED;
use tantivy::schema::Schema;
use tantivy::schema::TextFieldIndexing;
use tantivy::schema::TextOptions;
use tantivy::schema::Value;
use tantivy::tokenizer::LowerCaser;
use tantivy::tokenizer::NgramTokenizer;
use tantivy::tokenizer::RawTokenizer;
use tantivy::tokenizer::TextAnalyzer;

use crate::action::registry::RegisteredAction;

#[derive(Debug, Snafu)]
#[snafu(visibility(pub(crate)))]
#[non_exhaustive]
pub enum ActionSearchError {
    #[snafu(display("The action search index failed: {source}"))]
    #[non_exhaustive]
    Index {
        #[snafu(source(from(tantivy::TantivyError, Into::into)))]
        source: Box<dyn std::error::Error + Send + Sync>,
    },
}

const ID_LEN_FIELD_NAME: &str = "id_len";
/// Above what the n-gram clause gives an action that shares only some of the words.
const BOOST_TITLE: f32 = 100.0;
const BOOST_ID_RAW_PREFIX: f32 = 25.0;
const BOOST_ID_RAW_FUZZY: f32 = 8.0;
const BOOST_ID_SHORT_RAW_PREFIX: f32 = 20.0;
const BOOST_ID_SHORT_RAW_FUZZY: f32 = 6.0;
const BOOST_ID_TOKEN_PREFIX: f32 = 12.0;
const BOOST_CONTENT: f32 = 1.0;

#[non_exhaustive]
pub struct ActionSearchResult<'a> {
    pub action: &'a RegisteredAction,
    pub score: f32,
}

pub(crate) struct ActionSearch {
    pub(crate) reader: tantivy::IndexReader,
    pub(crate) query_parser: tantivy::query::QueryParser,
    pub(crate) title_parser: tantivy::query::QueryParser,
    pub(crate) title_fuzzy_parser: tantivy::query::QueryParser,
    pub(crate) id_text_field: Field,
    pub(crate) id_raw_field: Field,
    pub(crate) id_short_raw_field: Field,
    pub(crate) id_short_ngram_parser: tantivy::query::QueryParser,
}

impl ActionSearch {
    /// Build the in-memory action index and configure scoring.
    ///
    /// Fields:
    /// - `id` / `id_raw` (stored): raw action id (tokenized + raw lowercase).
    /// - `title`, `description`, `category`, `usage`, `full_help` (stored, indexed).
    /// - `id_len` (fast + stored): length of the id for a small length bonus.
    ///
    /// Scoring priority (handled by dis-max + boosts + tweak_score):
    /// 1) Title token-set (all query tokens must appear in title or usage; order-independent), so
    ///    "toggle soft wrap" finds "Set Soft Wrap", which takes `toggle`.
    /// 2) Title token-set fuzzy (typo tolerance; lower boost).
    /// 3) raw-id prefix (exact prefix) — highest boost.
    /// 4) raw-id fuzzy — typo tolerance.
    /// 5) short-id prefix (last segment, exact prefix) — snake_case friendly.
    /// 6) short-id fuzzy — typo tolerance for short ids.
    /// 7) short-id ngram match for typo tolerance.
    /// 8) token prefix on tokenized id — catches prefixes like "fi" -> "file" in
    ///    "keydo_file_search".
    /// 9) parsed content across text fields. Plus: shorter ids get a tiny bonus via `id_len` fast
    ///    field.
    pub fn build(
        actions: &AHashMap<crate::action::ActionId, RegisteredAction>,
    ) -> Result<Self, ActionSearchError> {
        let mut schema_builder = Schema::builder();
        let text_opts = TextOptions::default().set_indexing_options(
            TextFieldIndexing::default().set_index_option(IndexRecordOption::WithFreqsAndPositions),
        );

        let id_text_field = schema_builder.add_text_field("id", text_opts.clone().set_stored());
        let id_raw_field = schema_builder.add_text_field(
            "id_raw",
            TextOptions::default()
                .set_indexing_options(
                    TextFieldIndexing::default()
                        .set_tokenizer("id_raw_lower")
                        .set_index_option(IndexRecordOption::WithFreqsAndPositions),
                )
                .set_stored(),
        );
        let title_field = schema_builder.add_text_field("title", text_opts.clone().set_stored());
        let desc_field =
            schema_builder.add_text_field("description", text_opts.clone().set_stored());
        let category_field =
            schema_builder.add_text_field("category", text_opts.clone().set_stored());
        let usage_field = schema_builder.add_text_field("usage", text_opts.clone().set_stored());
        let full_help_field =
            schema_builder.add_text_field("full_help", text_opts.clone().set_stored());
        let id_short_raw_field = schema_builder.add_text_field(
            "id_short_raw",
            TextOptions::default()
                .set_indexing_options(
                    TextFieldIndexing::default()
                        .set_tokenizer("id_raw_lower")
                        .set_index_option(IndexRecordOption::WithFreqsAndPositions),
                )
                .set_stored(),
        );
        let id_short_ngram_field = schema_builder.add_text_field(
            "id_short_ngram",
            TextOptions::default()
                .set_indexing_options(
                    TextFieldIndexing::default()
                        .set_tokenizer("id_short_ngram")
                        .set_index_option(IndexRecordOption::WithFreqsAndPositions),
                )
                .set_stored(),
        );
        let id_len_field = schema_builder.add_u64_field(ID_LEN_FIELD_NAME, FAST | STORED);

        let schema = schema_builder.build();
        let index = Index::create_in_ram(schema.clone());
        // Keep action IDs as a single token but normalize to lowercase for case-insensitive prefix
        // matching and fuzzy queries.
        index.tokenizers().register(
            "id_raw_lower",
            TextAnalyzer::builder(RawTokenizer::default()).filter(LowerCaser).build(),
        );
        index.tokenizers().register(
            "id_short_ngram",
            TextAnalyzer::builder(
                NgramTokenizer::all_ngrams(3, 4)
                    .expect("id_short_ngram tokenizer requires valid ngram bounds"),
            )
            .filter(LowerCaser)
            .build(),
        );
        let mut writer = index.writer(15_000_000).context(IndexSnafu)?;

        for action in actions.values() {
            if !action.searchable {
                continue;
            }
            let title = action.metadata.title.as_str();
            let description = action.metadata.description.as_str();
            let category = action.metadata.category.as_str();
            let usage: &str = action.args_help.usage.as_ref();
            let full_help: &str = action.args_help.full.as_deref().unwrap_or("");
            let short_id = action.id.0.rsplit('.').next().unwrap_or(action.id.0);

            writer
                .add_document(doc!(
                    id_text_field => action.id.0,
                    id_raw_field => action.id.0,
                    id_short_raw_field => short_id,
                    id_short_ngram_field => short_id,
                    id_len_field => action.id.0.len() as u64,
                    title_field => title,
                    desc_field => description,
                    category_field => category,
                    usage_field => usage,
                    full_help_field => full_help,
                ))
                .context(IndexSnafu)?;
        }

        writer.commit().context(IndexSnafu)?;

        let reader = index
            .reader_builder()
            .reload_policy(ReloadPolicy::Manual)
            .try_into()
            .context(IndexSnafu)?;
        reader.reload().context(IndexSnafu)?;

        let mut query_parser = tantivy::query::QueryParser::for_index(
            &index,
            vec![
                title_field,
                desc_field,
                category_field,
                usage_field,
                full_help_field,
                id_text_field,
            ],
        );
        query_parser.set_conjunction_by_default();
        query_parser.set_field_boost(title_field, 2.0);
        query_parser.set_field_boost(id_text_field, 2.5);
        query_parser.set_field_boost(category_field, 1.5);
        // Allow prefix fuzzy matching on ID/text tokens to surface in-token prefixes like "pal".
        query_parser.set_field_fuzzy(id_text_field, true, 1, true);
        query_parser.set_field_fuzzy(title_field, true, 1, true);
        query_parser.set_field_fuzzy(desc_field, false, 2, true);
        query_parser.set_field_fuzzy(category_field, false, 1, true);

        let mut title_parser =
            tantivy::query::QueryParser::for_index(&index, vec![title_field, usage_field]);
        title_parser.set_conjunction_by_default();
        title_parser.set_field_boost(title_field, 2.0);

        let mut title_fuzzy_parser =
            tantivy::query::QueryParser::for_index(&index, vec![title_field]);
        title_fuzzy_parser.set_conjunction_by_default();
        title_fuzzy_parser.set_field_fuzzy(title_field, true, 1, true);

        let id_short_ngram_parser =
            tantivy::query::QueryParser::for_index(&index, vec![id_short_ngram_field]);

        Ok(ActionSearch {
            reader,
            query_parser,
            title_parser,
            title_fuzzy_parser,
            id_text_field,
            id_raw_field,
            id_short_raw_field,
            id_short_ngram_parser,
        })
    }

    fn build_query(&self, query_l: &str) -> DisjunctionMaxQuery {
        // Priority encoded in scoring:
        // 1) Title and usage token-set (all tokens present, any order), boosted.
        // 2) Title token-set fuzzy, lower boost.
        // 3) Prefix on id_raw (any length), high boost.
        // 4) Fuzzy on id_raw to allow small typos.
        // 5) Prefix on id_short_raw (last segment), snake_case friendly.
        // 6) Fuzzy on id_short_raw to allow small typos.
        // 7) short-id ngram match for typo tolerance.
        // 8) Token-level prefix on id_text to catch tokenized ids (keydo file_search).
        // 9) General parsed content query across title/desc/etc.
        let mut clauses: Vec<Box<dyn Query>> = Vec::with_capacity(9);

        if let Ok(title_query) = self.title_parser.parse_query(query_l) {
            clauses.push(Box::new(BoostQuery::new(title_query, BOOST_TITLE)));
        }
        if let Ok(title_fuzzy_query) = self.title_fuzzy_parser.parse_query(query_l) {
            clauses.push(Box::new(BoostQuery::new(title_fuzzy_query, 6.0)));
        }

        let id_raw_term = Term::from_field_text(self.id_raw_field, query_l);
        clauses.push(Box::new(BoostQuery::new(
            Box::new(FuzzyTermQuery::new_prefix(id_raw_term.clone(), 0, true)),
            BOOST_ID_RAW_PREFIX,
        )));
        clauses.push(Box::new(BoostQuery::new(
            Box::new(FuzzyTermQuery::new(id_raw_term, 2, true)),
            BOOST_ID_RAW_FUZZY,
        )));
        let id_short_term = Term::from_field_text(self.id_short_raw_field, query_l);
        clauses.push(Box::new(BoostQuery::new(
            Box::new(FuzzyTermQuery::new_prefix(id_short_term.clone(), 0, true)),
            BOOST_ID_SHORT_RAW_PREFIX,
        )));
        clauses.push(Box::new(BoostQuery::new(
            Box::new(FuzzyTermQuery::new(id_short_term, 2, true)),
            BOOST_ID_SHORT_RAW_FUZZY,
        )));
        if let Ok(id_short_ngram_query) = self.id_short_ngram_parser.parse_query(query_l) {
            clauses.push(Box::new(BoostQuery::new(id_short_ngram_query, 4.0)));
        }
        clauses.push(Box::new(BoostQuery::new(
            Box::new(FuzzyTermQuery::new_prefix(
                Term::from_field_text(self.id_text_field, query_l),
                0,
                true,
            )),
            BOOST_ID_TOKEN_PREFIX,
        )));

        if let Ok(parsed_content) = self.query_parser.parse_query(query_l) {
            clauses.push(Box::new(BoostQuery::new(parsed_content, BOOST_CONTENT)));
        }

        DisjunctionMaxQuery::new(clauses)
    }

    pub fn search_actions<'a>(
        &'a self,
        actions: &'a AHashMap<crate::action::ActionId, RegisteredAction>,
        query: &str,
        limit: usize,
    ) -> Result<Vec<ActionSearchResult<'a>>, ActionSearchError> {
        let query = query.trim();
        if query.is_empty() {
            return Ok(Vec::new());
        }
        let searcher = self.reader.searcher();
        let limit = limit.max(1);
        let query_l = query.to_lowercase();
        let query_dismax = self.build_query(&query_l);

        let top_docs = searcher
            .search(
                &query_dismax,
                &TopDocs::with_limit(limit.max(10)).tweak_score(
                    move |segment: &tantivy::SegmentReader| {
                        let len_reader = segment
                            .fast_fields()
                            .u64(ID_LEN_FIELD_NAME)
                            .expect("id_len fast field must exist")
                            .first_or_default_col(0);
                        move |doc: tantivy::DocId, score: f32| {
                            // Shorter ids get a tiny bonus to break near-ties deterministically.
                            let len = len_reader.get_val(doc);
                            score + 1.0 / (1.0 + len as f32)
                        }
                    },
                ),
            )
            .context(IndexSnafu)?;

        let mut results = Vec::with_capacity(top_docs.len());

        for (score, addr) in top_docs {
            let doc: tantivy::TantivyDocument = searcher.doc(addr).context(IndexSnafu)?;
            let Some(id_value) = doc.get_first(self.id_raw_field) else { continue };
            let Some(id_text) = id_value.as_str() else { continue };

            if let Some(action) = actions.values().find(|a| a.id.0 == id_text) {
                results.push(ActionSearchResult { action, score });
            }
        }

        results.truncate(limit);

        Ok(results)
    }
}

#[cfg(test)]
mod tests {
    use crate::action::Action;
    use crate::action::PluginTarget;
    use crate::action::Switch;
    use crate::action::registry::ActionRegistry;
    use crate::action::registry::ActionRegistryBuilder;
    use crate::plugin::Plugin;

    struct TestPlugin;

    impl Plugin for TestPlugin {
        type Requires = ();
    }

    struct ActFileSearch;
    impl Action for ActFileSearch {
        const ID: &'static str = "keydo_file_search.open_file_search";
        const TITLE: &'static str = "Open File Search";
        const DESCRIPTION: &'static str = "Open the file search panel";
        const CATEGORY: &'static str = "navigation";
        type Params = ();
        type Target = PluginTarget<TestPlugin>;
    }
    struct ActCommand;
    impl Action for ActCommand {
        const ID: &'static str = "keydo_command_palette.open_command_palette";
        const TITLE: &'static str = "Open Command Palette";
        const DESCRIPTION: &'static str = "Open the command palette";
        const CATEGORY: &'static str = "navigation";
        type Params = ();
        type Target = PluginTarget<TestPlugin>;
    }
    struct ActMove;
    impl Action for ActMove {
        const ID: &'static str = "keydo_simple_movement.move_down_line";
        const TITLE: &'static str = "Move Down Line";
        const DESCRIPTION: &'static str = "Move the cursor down one line";
        const CATEGORY: &'static str = "navigation";
        type Params = ();
        type Target = PluginTarget<TestPlugin>;
    }
    struct ToggleComments;
    impl Action for ToggleComments {
        const ID: &'static str = "keydo_core_actions.toggle_comments";
        const TITLE: &'static str = "Toggle Comments";
        const DESCRIPTION: &'static str = "Comment or uncomment the selected lines";
        const CATEGORY: &'static str = "editing";
        type Params = ();
        type Target = PluginTarget<TestPlugin>;
    }
    struct ToggleBlame;
    impl Action for ToggleBlame {
        const ID: &'static str = "keydo_git.toggle_blame";
        const TITLE: &'static str = "Toggle Blame";
        const DESCRIPTION: &'static str = "Show the blame gutter";
        const CATEGORY: &'static str = "git";
        type Params = Switch;
        type Target = PluginTarget<TestPlugin>;
    }
    struct ActHidden;
    impl Action for ActHidden {
        const ID: &'static str = "keydo_internal.hidden";
        const TITLE: &'static str = "Hidden Action";
        const DESCRIPTION: &'static str = "Not searchable";
        const CATEGORY: &'static str = "internal";
        const SEARCHABLE: bool = false;
        type Params = ();
        type Target = PluginTarget<TestPlugin>;
    }
    fn registry() -> ActionRegistry {
        let mut builder = ActionRegistryBuilder::new();
        builder.register_plugin_action::<ActFileSearch>().unwrap();
        builder.register_plugin_action::<ActCommand>().unwrap();
        builder.register_plugin_action::<ActMove>().unwrap();
        builder.register_plugin_action::<ActHidden>().unwrap();
        builder.finish().unwrap()
    }

    fn top_id<'a>(registry: &'a ActionRegistry, query: &str) -> Option<&'a str> {
        match registry.search_actions(query, 1) {
            Ok(mut r) => r.pop().map(|r| r.action.id.0),
            Err(e) => {
                eprintln!("search error for '{query}': {e}");
                None
            }
        }
    }

    #[test]
    fn prefix_matches_raw_id() {
        let reg = registry();
        let res_fi = reg.search_actions("keydo_fi", 3).unwrap();
        println!(
            "keydo_fi results: {:?}",
            res_fi.iter().map(|r| (r.action.id.0, r.score)).collect::<Vec<_>>()
        );
        assert_eq!(
            res_fi.first().map(|r| r.action.id.0),
            Some("keydo_file_search.open_file_search")
        );
        assert_eq!(top_id(&reg, "keydo_"), Some("keydo_file_search.open_file_search"));
        assert_eq!(top_id(&reg, "k"), Some("keydo_file_search.open_file_search"));
    }

    #[test]
    fn fuzzy_matches_raw_id() {
        let reg = registry();
        assert_eq!(top_id(&reg, "keydo_file"), Some("keydo_file_search.open_file_search"));
    }

    #[test]
    fn content_matches_still_work() {
        let reg = registry();
        assert_eq!(top_id(&reg, "file"), Some("keydo_file_search.open_file_search"));
    }

    #[test]
    fn short_prefix_prefers_file_search() {
        let reg = registry();
        let results = reg.search_actions("fi", 3).unwrap();
        println!(
            "fi results: {:?}",
            results.iter().map(|r| (r.action.id.0, r.score)).collect::<Vec<_>>()
        );
        assert_eq!(
            results.first().map(|r| r.action.id.0),
            Some("keydo_file_search.open_file_search")
        );
    }

    #[test]
    fn an_actions_arguments_count_with_its_title() {
        let mut builder = ActionRegistryBuilder::new();
        builder.register_plugin_action::<ToggleComments>().unwrap();
        builder.register_plugin_action::<ToggleBlame>().unwrap();
        let reg = builder.finish().unwrap();
        assert_eq!(top_id(&reg, "toggle blame"), Some("keydo_git.toggle_blame"));
        assert_eq!(top_id(&reg, "toggle comments"), Some("keydo_core_actions.toggle_comments"));
    }

    #[test]
    fn empty_query_returns_none() {
        let reg = registry();
        assert!(reg.search_actions("", 5).unwrap().is_empty());
        assert!(reg.search_actions("   ", 5).unwrap().is_empty());
    }

    #[test]
    fn hidden_actions_are_not_indexed() {
        let reg = registry();
        let results = reg.search_actions("hidden", 3).unwrap();
        assert!(results.is_empty());
        assert_ne!(top_id(&reg, "keydo_internal"), Some("keydo_internal.hidden"));
    }
}
