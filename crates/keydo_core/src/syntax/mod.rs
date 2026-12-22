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
use ropey::RopeSlice;
use serde::Deserialize;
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

pub(crate) use tree_house::highlighter::Highlight;
pub(crate) use tree_house::highlighter::HighlightEvent;

use crate::indent::query::IndentQuery;
use crate::syntax::config::Configuration;
use crate::syntax::config::FileType;
use crate::syntax::config::LanguageConfiguration;
use crate::syntax::scope::ScopeId;
use crate::transaction::ChangeSet;
use crate::transaction::Operation;

/// Optional overrides for language-specific editor behavior.
///
/// Fields mirror [`crate::config::EditorConfig`]; use `None` to inherit the global value.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct EditorConfigOverride {
    /// Override `EditorConfig::text_width`.
    pub text_width: Option<u16>,
    /// Override `EditorConfig::soft_wrap`.
    pub soft_wrap: Option<SoftWrapConfigOverride>,
}

/// Optional overrides for [`crate::config::SoftWrapConfig`].
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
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
    #[snafu(display("Failed to create new syntax"))]
    #[non_exhaustive]
    Syntax {
        error: String,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Failed to update syntax"))]
    #[non_exhaustive]
    Update {
        error: String,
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
        let inner = tree_house::Syntax::new(source, language.0, PARSE_TIMEOUT, &loader.0)
            .map_err(|e| SyntaxError::Syntax { error: e.to_string(), location: location!() })?;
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
        self.inner
            .update(new_text, PARSE_TIMEOUT, edits, &loader.0)
            .map_err(|e| SyntaxError::Update { error: e.to_string(), location: location!() })
    }

    /// The smallest node whose span covers `byte_range` (injection-layer-aware).
    ///
    /// Pass `b..b` for "the node at byte `b`". Backs selection expansion.
    pub(crate) fn node_for_byte_range(&self, byte_range: Range<usize>) -> Option<Node<'_>> {
        self.inner.descendant_for_byte_range(byte_range.start as u32, byte_range.end as u32)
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

    /// The smallest injection layer that includes `start..=end`.
    pub(crate) fn layer_for_byte_range(&self, start: u32, end: u32) -> Layer {
        self.inner.layer_for_byte_range(start, end)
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
        let layers: Vec<Layer> = self.layers_for_byte_range(byte, byte).collect();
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

    /// Whether a layer at `byte_pos` highlights it as `@comment` or `@comment.*`; `None` when no
    /// layer there highlights comments.
    pub(crate) fn is_comment_at(
        &self,
        source: RopeSlice,
        loader: &LanguageRegistry,
        byte_pos: u32,
    ) -> Option<bool> {
        let is_comment = |name: &str| name == "comment" || name.starts_with("comment.");
        self.layers_for_byte_range(byte_pos, byte_pos)
            .filter_map(|layer| {
                let layer = self.inner.layer(layer);
                let query = &loader.0.get_config(layer.language)?.highlight_query.query;
                if !query.captures().any(|(_, name)| is_comment(name)) {
                    return None;
                }
                let mut cursor =
                    InactiveQueryCursor::new(byte_pos..byte_pos + 1, TREE_SITTER_MATCH_LIMIT)
                        .execute_query(query, &layer.tree()?.root_node(), source);
                while let Some((mat, idx)) = cursor.next_matched_node() {
                    let node = mat.matched_node(idx);
                    if is_comment(query.capture_name(node.capture))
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
    config: Arc<LanguageConfiguration>,
    syntax: OnceLock<Option<SyntaxConfig>>,
    indent_query: OnceLock<Option<IndentQuery>>,
}

impl LanguageData {
    fn new(config: LanguageConfiguration) -> Self {
        Self { config: Arc::new(config), syntax: OnceLock::new(), indent_query: OnceLock::new() }
    }

    pub fn config(&self) -> &Arc<LanguageConfiguration> {
        &self.config
    }

    /// Loads the grammar and compiles the highlights, injections and locals for the language.
    fn compile_syntax_config(
        config: &LanguageConfiguration,
        read_query: impl Fn(&str, &str) -> String,
    ) -> Result<Option<SyntaxConfig>, SyntaxConfigError> {
        let name = &config.name;
        let parser_name = config.grammar.as_deref().unwrap_or(name);
        let grammar =
            keydo_loader::grammar::runtime::get_language(parser_name).context(LoadGrammarSnafu)?;
        let Some(grammar) = grammar else {
            tracing::info!(
                "Skipping syntax config for '{name}' because the parser's shared library does not exist",
            );
            return Ok(None);
        };
        let highlight_query_text = read_query(name, "highlights.scm");
        if highlight_query_text.trim().is_empty() {
            tracing::warn!(
                "no highlight queries for '{name}': the grammar loaded but \
                 queries/{name}/highlights.scm was not found (or is empty) in any runtime dir \
                 {:?} — syntax highlighting will be disabled for this language",
                keydo_loader::runtime_dirs(),
            );
        }
        let injection_query_text = read_query(name, "injections.scm");
        let local_query_text = read_query(name, "locals.scm");
        let config = SyntaxConfig::new(
            grammar,
            &highlight_query_text,
            &injection_query_text,
            &local_query_text,
        )
        .map_err(|e| SyntaxConfigError::CompileSyntax {
            name: name.to_string(),
            error: e.to_string(),
            location: location!(),
        })?;
        config.configure(|capture_name| Some(ScopeId::intern(capture_name).highlight()));

        Ok(Some(config))
    }

    fn syntax_config(&self) -> Option<&SyntaxConfig> {
        self.syntax
            .get_or_init(|| {
                Self::compile_syntax_config(&self.config, read_query)
                    .map_err(|err| {
                        tracing::error!("Failed to compile syntax config: {err:?}");
                    })
                    .ok()
                    .flatten()
            })
            .as_ref()
    }

    /// Compiles the language's `indents.scm`; `None` when it has none.
    fn compile_indent_query(
        grammar: Grammar,
        config: &LanguageConfiguration,
        read_query: impl Fn(&str, &str) -> String,
    ) -> Result<Option<IndentQuery>, SyntaxConfigError> {
        let name = &config.name;
        let text = read_query(name, "indents.scm");
        if text.trim().is_empty() {
            return Ok(None);
        }
        IndentQuery::new(grammar, &text).map(Some).map_err(|e| SyntaxConfigError::CompileIndents {
            name: name.to_string(),
            error: e.to_string(),
            location: location!(),
        })
    }

    fn indent_query(&self) -> Option<&IndentQuery> {
        self.indent_query
            .get_or_init(|| {
                let grammar = self.syntax_config()?.grammar;
                Self::compile_indent_query(grammar, &self.config, read_query)
                    .map_err(|err| tracing::error!("{err:?}"))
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
    #[snafu(display("Failed to load languages configuration"))]
    #[non_exhaustive]
    UserLangConfig {
        #[snafu(source(from(keydo_loader::config::ConfigError, Box::new)))]
        source: Box<keydo_loader::config::ConfigError>,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Failed to build language glob matcher"))]
    #[non_exhaustive]
    Globset {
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
    #[snafu(display("Failed to load grammar"))]
    #[non_exhaustive]
    LoadGrammar {
        source: keydo_loader::grammar::runtime::GrammarRuntimeError,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Failed to compile highlights for '{name}'"))]
    #[non_exhaustive]
    CompileSyntax {
        name: String,
        error: String,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Failed to compile indents.scm for '{name}': {error}"))]
    #[non_exhaustive]
    CompileIndents {
        name: String,
        error: String,
        #[snafu(implicit)]
        location: Location,
    },
}

#[derive(Debug, Default)]
pub struct LanguageRegistry(Languages);

impl LanguageRegistry {
    pub fn new(config: Configuration) -> Result<Self, LanguageRegistryError> {
        Languages::new(config).map(Self)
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
}

#[cfg(test)]
impl LanguageRegistry {
    /// Keydo's own languages with queries from this source tree's `runtime/`, so tests don't read
    /// whatever is installed. Grammars still come from the runtime directories.
    pub(crate) fn from_source_tree() -> Self {
        let config = keydo_loader::config::default_lang_config().try_into().expect("valid");
        let registry = Self::new(config).expect("built-in languages load");
        let queries = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime/queries");
        let read = |lang: &str, file: &str| {
            std::fs::read_to_string(queries.join(lang).join(file)).unwrap_or_default()
        };
        for data in &registry.0.languages {
            let syntax = LanguageData::compile_syntax_config(&data.config, read)
                .expect("the source tree's queries compile");
            let indent_query = syntax.as_ref().and_then(|syntax| {
                LanguageData::compile_indent_query(syntax.grammar, &data.config, read)
                    .expect("the source tree's indent queries compile")
            });
            data.syntax.set(syntax).expect("not compiled yet");
            data.indent_query.set(indent_query).expect("not compiled yet");
        }
        registry
    }
}

impl Languages {
    fn new(config: Configuration) -> Result<Self, LanguageRegistryError> {
        let mut languages = Vec::with_capacity(config.language.len());
        let mut languages_by_extension = HashMap::new();
        let mut languages_by_shebang = HashMap::new();
        let mut file_type_globs = Vec::new();

        for config in config.language {
            let language = Language::at(languages.len());

            for file_type in &config.file_types {
                match file_type {
                    FileType::Extension(extension) => {
                        languages_by_extension.insert(extension.clone(), language);
                    }
                    FileType::Glob { glob } => {
                        file_type_globs
                            .push(FileTypeGlob::new(glob.clone(), language).context(GlobsetSnafu)?);
                    }
                }
            }
            for shebang in &config.shebangs {
                languages_by_shebang.insert(shebang.clone(), language);
            }

            languages.push(LanguageData::new(config));
        }

        Ok(Self {
            languages,
            languages_by_extension,
            languages_by_shebang,
            languages_glob_matcher: FileTypeGlobMatcher::new(file_type_globs)
                .context(GlobsetSnafu)?,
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
            if let Some(injection_regex) = &data.config.injection_regex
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
        use regex_cursor::engines::meta::Regex;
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

pub fn read_query(lang: &str, query_filename: &str) -> String {
    match keydo_loader::grammar::runtime::load_runtime_file(lang, query_filename) {
        Ok(text) => text,
        // A missing file is normal for optional queries (injections/locals) and is
        // surfaced for highlights by the caller; only louder IO failures are worth a log here.
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(err) => {
            tracing::warn!("failed to read queries/{lang}/{query_filename}: {err}");
            String::new()
        }
    }
}

#[derive(Debug)]
struct FileTypeGlob {
    glob: globset::Glob,
    language: Language,
}

impl FileTypeGlob {
    fn new(glob: String, language: Language) -> Result<Self, globset::Error> {
        let glob = globset::Glob::new(&glob)?;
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
