use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;
use std::ops::RangeBounds;
use std::path::Path;
use std::sync::Arc;
use std::sync::LazyLock;
use std::sync::OnceLock;
use std::time::Duration;

use Operation::*;
use keydo_stdx::error::with_causes;
use regex_cursor::engines::meta::Regex;
use ropey::RopeSlice;
use smallvec::SmallVec;
use snafu::Location;
use snafu::ResultExt;
use snafu::Snafu;
use snafu::location;
use tree_house::InjectionLanguageMarker;
use tree_house::LanguageConfig as SyntaxConfig;
use tree_house::LanguageLoader;
use tree_house::Layer;
use tree_house::Syntax as TreeHouseSyntax;
use tree_house::TREE_SITTER_MATCH_LIMIT;
use tree_house::highlighter;
use tree_house::tree_sitter::Grammar;
use tree_house::tree_sitter::InactiveQueryCursor;
use tree_house::tree_sitter::InputEdit;
use tree_house::tree_sitter::Node;
use tree_house::tree_sitter::Point;
use tree_house::tree_sitter::Tree;

pub mod config;
pub mod scope;
pub mod textobject;

pub(crate) use tree_house::highlighter::Highlight;
pub(crate) use tree_house::highlighter::HighlightEvent;

use crate::indent::query::IndentQuery;
use crate::syntax::config::FileType;
use crate::syntax::config::LanguageConfig;
use crate::syntax::scope::ScopeId;
use crate::syntax::textobject::TextObjectQuery;
use crate::transaction::ChangeSet;
use crate::transaction::Operation;

/// Optional overrides for language-specific editor behavior.
///
/// Fields mirror [`crate::config::EditorConfig`]; use `None` to inherit the global value.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct EditorConfigOverride {
    /// Override `EditorConfig::text_width`.
    pub text_width: Option<u16>,
    /// Override `EditorConfig::soft_wrap`.
    pub soft_wrap: Option<SoftWrapConfigOverride>,
    /// Override `EditorConfig::format`, under what `.editorconfig` says.
    pub format: FormatConfigOverride,
}

/// Optional overrides for [`crate::config::FormatConfig`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct FormatConfigOverride {
    /// Override `FormatConfig::trim_trailing_whitespace`.
    pub trim_trailing_whitespace: Option<bool>,
    /// Override `FormatConfig::insert_final_newline`.
    pub insert_final_newline: Option<bool>,
    /// Override `FormatConfig::on_save`.
    pub on_save: Option<bool>,
    /// The formatter a plugin registered under this name; `None` formats nothing. Set per
    /// language only, as `FormatConfig` has no formatter. Building the editor fails on a name
    /// nobody registered.
    pub formatter: Option<String>,
}

/// Optional overrides for [`crate::config::SoftWrapConfig`].
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct SoftWrapConfigOverride {
    /// Override `SoftWrapConfig::enable`.
    pub enable: Option<bool>,
    /// Override `SoftWrapConfig::max_wrap`.
    pub max_wrap: Option<u16>,
    /// Override `SoftWrapConfig::max_indent_retain`.
    pub max_indent_retain: Option<u16>,
    /// Override `SoftWrapConfig::wrap_indicator`.
    pub wrap_indicator: Option<String>,
    /// Override `SoftWrapConfig::wrap_at_text_width`.
    pub wrap_at_text_width: Option<bool>,
}

#[derive(Debug, Snafu)]
#[snafu(visibility(pub(crate)))]
#[non_exhaustive]
pub enum SyntaxError {
    #[snafu(display("Could not parse the text"))]
    #[non_exhaustive]
    Syntax {
        source: Box<dyn std::error::Error + Send + Sync>,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Could not update the syntax tree"))]
    #[non_exhaustive]
    Update {
        source: Box<dyn std::error::Error + Send + Sync>,
        #[snafu(implicit)]
        location: Location,
    },
}

/// A language the [`LanguageRegistry`] knows.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub struct Language(tree_house::Language);

impl Language {
    fn at(idx: usize) -> Self {
        Self(tree_house::Language::new(u32::try_from(idx).expect("fewer than 2^32 languages")))
    }

    fn idx(self) -> usize {
        self.0.idx()
    }
}

pub struct Syntax {
    inner: TreeHouseSyntax,
}

const PARSE_TIMEOUT: Duration = Duration::from_millis(500); // half a second is pretty generous

pub(crate) type Highlighter<'a> = highlighter::Highlighter<'a, 'a, Languages>;

impl Syntax {
    pub fn new(
        source: RopeSlice,
        language: Language,
        loader: &LanguageRegistry,
    ) -> Result<Self, SyntaxError> {
        let inner =
            tree_house::Syntax::new(source, language.0, PARSE_TIMEOUT, &loader.0).map_err(|e| {
                SyntaxError::Syntax { source: e.to_string().into(), location: location!() }
            })?;
        Ok(Self { inner })
    }

    pub(crate) fn highlighter<'a>(
        &'a self,
        source: RopeSlice<'a>,
        loader: &'a LanguageRegistry,
        range: impl RangeBounds<u32>,
    ) -> Highlighter<'a> {
        Highlighter::new(&self.inner, source, &loader.0, range)
    }

    pub(crate) fn update(
        &mut self,
        new_text: RopeSlice<'_>,
        edits: &[InputEdit],
        loader: &LanguageRegistry,
    ) -> Result<(), SyntaxError> {
        self.inner.update(new_text, PARSE_TIMEOUT, edits, &loader.0).map_err(|e| {
            SyntaxError::Update { source: e.to_string().into(), location: location!() }
        })
    }

    /// The smallest node whose span covers `byte_range` (injection-layer-aware).
    ///
    /// Pass `b..b` for "the node at byte `b`". Backs selection expansion.
    pub(crate) fn node_for_byte_range(&self, byte_range: Range<usize>) -> Option<Node<'_>> {
        self.inner.descendant_for_byte_range(byte_range.start as u32, byte_range.end as u32)
    }

    /// The smallest node covering `byte_range` in the layer that holds its first byte, though the
    /// layer may end where the range does.
    pub(crate) fn node_in_layer_at_start(&self, byte_range: Range<usize>) -> Option<Node<'_>> {
        let (start, end) = (byte_range.start as u32, byte_range.end as u32);
        self.inner
            .tree_for_byte_range(start, start)
            .root_node()
            .descendant_for_byte_range(start, end)
    }

    /// The smallest named node whose span covers `start..end`.
    pub(crate) fn named_descendant_for_byte_range(&self, start: u32, end: u32) -> Option<Node<'_>> {
        self.inner.named_descendant_for_byte_range(start, end)
    }

    pub(crate) fn root_layer(&self) -> Layer {
        self.inner.root()
    }

    pub(crate) fn root_language(&self) -> Language {
        self.layer_language(self.root_layer())
    }

    pub(crate) fn layer_language(&self, layer: Layer) -> Language {
        Language(self.inner.layer(layer).language)
    }

    /// The layers that include `start..=end`, from the root to the smallest.
    pub(crate) fn layers_for_byte_range(
        &self,
        start: u32,
        end: u32,
    ) -> impl Iterator<Item = Layer> + use<'_> {
        self.inner.layers_for_byte_range(start, end)
    }

    pub(crate) fn tree(&self) -> &Tree {
        self.inner.tree()
    }

    /// The layer whose tree indents `byte`: the smallest that includes it, or the outermost of
    /// the layers around it in that one's language, since a same-language injection like a Rust
    /// macro's token trees has no tree worth indenting by.
    pub(crate) fn indent_layer(&self, byte: u32) -> Layer {
        let layers: SmallVec<[Layer; 4]> = self.layers_for_byte_range(byte, byte).collect();
        let mut layers = layers.into_iter().rev();
        let mut layer = layers.next().expect("the root layer includes every byte");
        let language = self.layer_language(layer);
        for outer in layers {
            if self.layer_language(outer) != language {
                break;
            }
            layer = outer;
        }
        layer
    }

    /// `layer`'s own tree, which a layer that has not been parsed lacks.
    pub(crate) fn layer_tree(&self, layer: Layer) -> Option<&Tree> {
        self.inner.layer(layer).tree()
    }

    /// Whether a layer at `byte_pos` highlights it as `@{capture}` or `@{capture}.*`, like
    /// `comment`; `None` when no layer there has that capture.
    pub(crate) fn highlights_as(
        &self,
        source: RopeSlice,
        loader: &LanguageRegistry,
        byte_pos: u32,
        capture: &str,
    ) -> Option<bool> {
        let is_capture = |name: &str| {
            name.strip_prefix(capture).is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
        };
        self.layers_for_byte_range(byte_pos, byte_pos)
            .filter_map(|layer| {
                let layer = self.inner.layer(layer);
                let query = &loader.0.get_config(layer.language)?.highlight_query.query;
                if !query.captures().any(|(_, name)| is_capture(name)) {
                    return None;
                }
                let mut cursor =
                    InactiveQueryCursor::new(byte_pos..byte_pos + 1, TREE_SITTER_MATCH_LIMIT)
                        .execute_query(query, &layer.tree()?.root_node(), source);
                while let Some((mat, idx)) = cursor.next_matched_node() {
                    let node = mat.matched_node(idx);
                    if is_capture(query.capture_name(node.capture))
                        && node.node.byte_range().contains(&byte_pos)
                    {
                        return Some(true);
                    }
                }
                Some(false)
            })
            .reduce(|a, b| a || b)
    }
}

#[derive(Debug)]
pub struct LanguageData {
    config: Arc<LanguageConfig>,
    injection_regex: Option<Regex>,
    syntax: OnceLock<Option<SyntaxConfig>>,
    indent_query: OnceLock<Option<IndentQuery>>,
    textobject_query: OnceLock<Option<TextObjectQuery>>,
}

impl LanguageData {
    fn new(config: LanguageConfig) -> Result<Self, LanguageRegistryError> {
        let injection_regex =
            config.injection_regex.as_deref().map(Regex::new).transpose().map_err(|err| {
                LanguageRegistryError::InjectionRegex {
                    language: config.name.clone(),
                    source: Box::new(err),
                    location: location!(),
                }
            })?;
        Ok(Self {
            config: Arc::new(config),
            injection_regex,
            syntax: OnceLock::new(),
            indent_query: OnceLock::new(),
            textobject_query: OnceLock::new(),
        })
    }

    pub fn config(&self) -> &Arc<LanguageConfig> {
        &self.config
    }

    /// Loads the grammar and compiles the highlights, injections and locals for the language.
    fn compile_syntax_config(
        config: &LanguageConfig,
    ) -> Result<Option<SyntaxConfig>, SyntaxConfigError> {
        let name = &config.name;
        let Some(grammar) = &config.grammar else { return Ok(None) };
        let grammar = keydo_loader::grammar::get_language(&grammar.name)?;
        let Some(grammar) = grammar else {
            tracing::info!(
                "Skipping syntax config for '{name}' because the parser's shared library does not exist",
            );
            return Ok(None);
        };
        let queries = &config.queries;
        if queries.highlights.as_str().trim().is_empty() {
            tracing::warn!("no highlights for '{name}': its highlights query is empty");
        }
        let config = SyntaxConfig::new(
            grammar,
            queries.highlights.as_str(),
            queries.injections.as_str(),
            queries.locals.as_str(),
        )
        .map_err(|e| SyntaxConfigError::CompileSyntax {
            name: name.to_string(),
            source: Box::new(e),
            location: location!(),
        })?;
        config.configure(|capture_name| Some(ScopeId::intern(capture_name).highlight()));

        Ok(Some(config))
    }

    /// Whether the grammar is installed and the queries compile against it: `Ok(false)` when the
    /// language has no grammar or it is not built, and an error when the grammar does not load or
    /// a query does not compile.
    pub fn check_syntax(&self) -> Result<bool, SyntaxConfigError> {
        let Some(syntax) = Self::compile_syntax_config(&self.config)? else { return Ok(false) };
        Self::compile_indent_query(syntax.grammar, &self.config)?;
        Self::compile_textobject_query(syntax.grammar, &self.config)?;
        Ok(true)
    }

    fn syntax_config(&self) -> Option<&SyntaxConfig> {
        self.syntax
            .get_or_init(|| {
                Self::compile_syntax_config(&self.config)
                    .map_err(|err| {
                        // Each cause names the language or grammar it is about.
                        tracing::error!("{}", with_causes(&err));
                    })
                    .ok()
                    .flatten()
            })
            .as_ref()
    }

    /// Compiles the language's indent query; `None` when it is empty.
    fn compile_indent_query(
        grammar: Grammar,
        config: &LanguageConfig,
    ) -> Result<Option<IndentQuery>, SyntaxConfigError> {
        let name = &config.name;
        let text = config.queries.indents.as_str();
        if text.trim().is_empty() {
            return Ok(None);
        }
        IndentQuery::new(grammar, text).map(Some).map_err(|e| SyntaxConfigError::CompileIndents {
            name: name.to_string(),
            source: Box::new(e),
            location: location!(),
        })
    }

    fn indent_query(&self) -> Option<&IndentQuery> {
        self.indent_query
            .get_or_init(|| {
                let grammar = self.syntax_config()?.grammar;
                Self::compile_indent_query(grammar, &self.config)
                    .map_err(|err| tracing::error!("{}", with_causes(&err)))
                    .ok()
                    .flatten()
            })
            .as_ref()
    }

    /// Compiles the language's text object query; `None` when it is empty.
    fn compile_textobject_query(
        grammar: Grammar,
        config: &LanguageConfig,
    ) -> Result<Option<TextObjectQuery>, SyntaxConfigError> {
        let text = config.queries.textobjects.as_str();
        if text.trim().is_empty() {
            return Ok(None);
        }
        TextObjectQuery::new(grammar, text).map(Some).map_err(|e| {
            SyntaxConfigError::CompileTextObjects {
                name: config.name.clone(),
                source: Box::new(e),
                location: location!(),
            }
        })
    }

    fn textobject_query(&self) -> Option<&TextObjectQuery> {
        self.textobject_query
            .get_or_init(|| {
                let grammar = self.syntax_config()?.grammar;
                Self::compile_textobject_query(grammar, &self.config)
                    .map_err(|err| tracing::error!("{}", with_causes(&err)))
                    .ok()
                    .flatten()
            })
            .as_ref()
    }
}

/// The configured languages, as tree-house loads them.
#[derive(Debug, Default)]
pub(crate) struct Languages {
    languages: Vec<LanguageData>,
    languages_by_extension: HashMap<String, Language>,
    languages_by_shebang: HashMap<String, Language>,
    languages_glob_matcher: FileTypeGlobMatcher,
}

#[derive(Debug, Snafu)]
#[snafu(visibility(pub(crate)))]
#[non_exhaustive]
pub enum LanguageRegistryError {
    #[snafu(display("Could not compile the injection regex for the language '{language}'"))]
    #[non_exhaustive]
    InjectionRegex {
        language: String,
        source: Box<dyn std::error::Error + Send + Sync>,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("{language} has a file type glob that does not parse"))]
    #[non_exhaustive]
    Globset {
        language: String,
        #[snafu(source(from(globset::Error, Box::new)))]
        source: Box<dyn std::error::Error + Send + Sync>,
        #[snafu(implicit)]
        location: Location,
    },

    /// Each glob parsed alone, so this is the set of them failing to build.
    #[snafu(display("Could not combine the file type globs"))]
    #[non_exhaustive]
    GlobMatcher {
        #[snafu(source(from(globset::Error, Box::new)))]
        source: Box<dyn std::error::Error + Send + Sync>,
        #[snafu(implicit)]
        location: Location,
    },
}

#[derive(Debug, Snafu)]
#[snafu(visibility(pub(crate)))]
#[non_exhaustive]
pub enum SyntaxConfigError {
    #[snafu(transparent)]
    #[non_exhaustive]
    LoadGrammar { source: keydo_loader::grammar::GrammarRuntimeError },

    #[snafu(display("Could not compile the queries for '{name}'"))]
    #[non_exhaustive]
    CompileSyntax {
        name: String,
        source: Box<dyn std::error::Error + Send + Sync>,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Could not compile the indent query for '{name}'"))]
    #[non_exhaustive]
    CompileIndents {
        name: String,
        source: Box<dyn std::error::Error + Send + Sync>,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Could not compile the text object query for '{name}'"))]
    #[non_exhaustive]
    CompileTextObjects {
        name: String,
        source: Box<dyn std::error::Error + Send + Sync>,
        #[snafu(implicit)]
        location: Location,
    },
}

#[derive(Debug, Default)]
pub struct LanguageRegistry(Languages);

impl LanguageRegistry {
    pub fn new(
        languages: impl IntoIterator<Item = LanguageConfig>,
    ) -> Result<Self, LanguageRegistryError> {
        Languages::new(languages).map(Self)
    }

    pub fn language(&self, lang: Language) -> &LanguageData {
        self.0.language(lang)
    }

    pub fn language_for_name(&self, name: impl PartialEq<String>) -> Option<Language> {
        self.0.language_for_name(name)
    }

    pub fn language_for_match(&self, text: RopeSlice) -> Option<Language> {
        self.0.language_for_match(text)
    }

    pub fn language_for_filename(&self, path: &Path) -> Option<Language> {
        self.0.language_for_filename(path)
    }

    pub fn language_for_shebang(&self, text: RopeSlice) -> Option<Language> {
        self.0.language_for_shebang(text)
    }

    pub(crate) fn indent_query(&self, lang: Language) -> Option<&IndentQuery> {
        self.0.language(lang).indent_query()
    }

    pub(crate) fn textobject_query(&self, lang: Language) -> Option<&TextObjectQuery> {
        self.0.language(lang).textobject_query()
    }
}

impl Languages {
    fn new(
        configs: impl IntoIterator<Item = LanguageConfig>,
    ) -> Result<Self, LanguageRegistryError> {
        let mut languages = Vec::new();
        let mut languages_by_extension = HashMap::new();
        let mut languages_by_shebang = HashMap::new();
        let mut file_type_globs = Vec::new();

        for config in configs {
            let language = Language::at(languages.len());

            for file_type in &config.file_types {
                match file_type {
                    FileType::Extension(extension) => {
                        languages_by_extension.insert(extension.clone(), language);
                    }
                    FileType::Glob(glob) => {
                        file_type_globs.push(
                            FileTypeGlob::new(glob.clone(), language)
                                .context(GlobsetSnafu { language: config.name.clone() })?,
                        );
                    }
                }
            }
            for shebang in &config.shebangs {
                languages_by_shebang.insert(shebang.clone(), language);
            }

            languages.push(LanguageData::new(config)?);
        }

        Ok(Self {
            languages,
            languages_by_extension,
            languages_by_shebang,
            languages_glob_matcher: FileTypeGlobMatcher::new(file_type_globs)
                .context(GlobMatcherSnafu)?,
        })
    }

    pub fn language(&self, lang: Language) -> &LanguageData {
        &self.languages[lang.idx()]
    }

    pub fn language_for_name(&self, name: impl PartialEq<String>) -> Option<Language> {
        self.languages
            .iter()
            .enumerate()
            .find_map(|(idx, config)| (name == config.config.name).then_some(Language::at(idx)))
    }

    pub fn language_for_match(&self, text: RopeSlice) -> Option<Language> {
        // PERF: If the name matches up with the id, then this saves the need to do expensive regex.
        let shortcircuit = self.language_for_name(text);
        if shortcircuit.is_some() {
            return shortcircuit;
        }

        // If the name did not match up with a known id, then match on injection regex.

        let mut best_match_length = 0;
        let mut best_match_position = None;
        for (idx, data) in self.languages.iter().enumerate() {
            if let Some(injection_regex) = &data.injection_regex
                && let Some(mat) = injection_regex.find(regex_cursor::Input::new(text))
            {
                let length = mat.end() - mat.start();
                if length > best_match_length {
                    best_match_position = Some(idx);
                    best_match_length = length;
                }
            }
        }

        best_match_position.map(Language::at)
    }

    pub fn language_for_filename(&self, path: &Path) -> Option<Language> {
        self.languages_glob_matcher.language_for_path(path).or_else(|| {
            path.extension()
                .and_then(|extension| extension.to_str())
                .and_then(|extension| self.languages_by_extension.get(extension).copied())
        })
    }

    fn language_for_shebang_marker(&self, marker: RopeSlice) -> Option<Language> {
        let shebang: Cow<str> = marker.into();
        self.languages_by_shebang.get(shebang.as_ref()).copied()
    }

    pub fn language_for_shebang(&self, text: RopeSlice) -> Option<Language> {
        // NOTE: this is slightly different than the one for injection markers in tree-house. It
        // is anchored at the beginning.
        const SHEBANG: &str = r"^#!\s*(?:\S*[/\\](?:env\s+(?:\-\S+\s+)*)?)?([^\s\.\d]+)";
        static SHEBANG_REGEX: LazyLock<Regex> = LazyLock::new(|| Regex::new(SHEBANG).unwrap());

        let marker = SHEBANG_REGEX
            .captures_iter(regex_cursor::Input::new(text))
            .map(|cap| text.byte_slice(cap.get_group(1).unwrap().range()))
            .next()?;
        self.language_for_shebang_marker(marker)
    }
}

impl LanguageLoader for Languages {
    fn language_for_marker(&self, marker: InjectionLanguageMarker) -> Option<tree_house::Language> {
        let language = match marker {
            InjectionLanguageMarker::Name(name) => self.language_for_name(name),
            InjectionLanguageMarker::Match(text) => self.language_for_match(text),
            InjectionLanguageMarker::Filename(text) => {
                let path: Cow<str> = text.into();
                self.language_for_filename(Path::new(path.as_ref()))
            }
            InjectionLanguageMarker::Shebang(text) => self.language_for_shebang_marker(text),
        };
        language.map(|language| language.0)
    }

    fn get_config(&self, lang: tree_house::Language) -> Option<&SyntaxConfig> {
        self.languages[lang.idx()].syntax_config()
    }
}

pub(crate) fn generate_input_edits(old_text: RopeSlice, changeset: &ChangeSet) -> Vec<InputEdit> {
    let mut old_pos = 0;
    let mut edits = Vec::new();

    if changeset.changes.is_empty() {
        return edits;
    }

    let mut iter = changeset.changes.iter().peekable();

    while let Some(change) = iter.next() {
        let len = match change {
            Delete(i) | Retain(i) => *i,
            Insert(_) => 0,
        };
        let mut old_end = old_pos + len;

        match change {
            Retain(_) => {}
            Delete(_) => {
                let start_byte = old_text.char_to_byte(old_pos) as u32;
                let old_end_byte = old_text.char_to_byte(old_end) as u32;

                edits.push(InputEdit {
                    start_byte,
                    old_end_byte,
                    new_end_byte: start_byte,
                    start_point: Point::ZERO,
                    old_end_point: Point::ZERO,
                    new_end_point: Point::ZERO,
                });
            }
            Insert(s) => {
                let start_byte = old_text.char_to_byte(old_pos) as u32;

                if let Some(Delete(len)) = iter.peek() {
                    old_end = old_pos + len;
                    let old_end_byte = old_text.char_to_byte(old_end) as u32;

                    iter.next();

                    edits.push(InputEdit {
                        start_byte,
                        old_end_byte,
                        new_end_byte: start_byte + s.len() as u32,
                        start_point: Point::ZERO,
                        old_end_point: Point::ZERO,
                        new_end_point: Point::ZERO,
                    });
                } else {
                    edits.push(InputEdit {
                        start_byte,
                        old_end_byte: start_byte,
                        new_end_byte: start_byte + s.len() as u32,
                        start_point: Point::ZERO,
                        old_end_point: Point::ZERO,
                        new_end_point: Point::ZERO,
                    });
                }
            }
        }
        old_pos = old_end;
    }
    edits
}

#[derive(Debug)]
struct FileTypeGlob {
    glob: globset::Glob,
    language: Language,
}

impl FileTypeGlob {
    fn new(glob: String, language: Language) -> Result<Self, globset::Error> {
        let anywhere = !glob.starts_with('/') && !glob.starts_with("**/");
        let glob = globset::Glob::new(&if anywhere { format!("**/{glob}") } else { glob })?;
        Ok(Self { glob, language })
    }
}

#[derive(Debug, Default)]
struct FileTypeGlobMatcher {
    matcher: globset::GlobSet,
    file_types: Vec<FileTypeGlob>,
}

impl FileTypeGlobMatcher {
    fn new(file_types: Vec<FileTypeGlob>) -> Result<Self, globset::Error> {
        let mut builder = globset::GlobSetBuilder::new();
        for file_type in &file_types {
            builder.add(file_type.glob.clone());
        }

        Ok(Self { matcher: builder.build()?, file_types })
    }

    fn language_for_path(&self, path: &Path) -> Option<Language> {
        self.matcher
            .matches(path)
            .iter()
            .filter_map(|idx| self.file_types.get(*idx))
            .max_by_key(|file_type| file_type.glob.glob().len())
            .map(|file_type| file_type.language)
    }
}
