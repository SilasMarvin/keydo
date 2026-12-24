use std::any::TypeId;
use std::any::type_name;
use std::cmp::Ordering;
use std::sync::Arc;

use ahash::AHashMap;
use snafu::Snafu;
use tracing::warn;

use crate::Tendril;
use crate::action::Action;
use crate::action::ActionId;
use crate::action::PluginTarget;
use crate::action::WidgetActionIn;
use crate::action::invocation::ActionInvocation;
use crate::action::registry::ActionRegistry;
use crate::action::registry::WidgetDispatch;
use crate::action::sealed::TargetSealed;
use crate::attachment::Attachment;
use crate::attachment::AttachmentTarget;
use crate::context::CtxMut;
use crate::context::InWindow;
use crate::mode::Mode;
use crate::mode::ModeId;
use crate::plugin::Plugin;
use crate::term::KeyCode;
use crate::term::KeyModifiers;
use crate::tui::widget::Renderable;

pub mod continuation;
pub mod group;

use continuation::ContinuedGroup;
use continuation::KeyContinuation;
use continuation::KeyContinuations;
use group::KeyGroup;
use group::KeyGroupBuilder;

/// What a binding that runs code is called when it has no title.
const INLINE_TITLE: &str = "Inline Action";

type InlineActionHandler =
    Arc<dyn for<'c> Fn(&mut CtxMut<'c, InWindow>) -> anyhow::Result<()> + Send + Sync>;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LayerId(Tendril);

impl LayerId {
    pub fn new(id: impl Into<Tendril>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

impl std::fmt::Display for LayerId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct KeyChord {
    pub code: KeyCode,
    pub modifiers: KeyModifiers,
}

/// The inverse of parsing a chord: `Ctrl+Alt+x`, `PageUp`, `g`.
impl std::fmt::Display for KeyChord {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (modifier, name) in [
            (KeyModifiers::CONTROL, "Ctrl"),
            (KeyModifiers::ALT, "Alt"),
            (KeyModifiers::SHIFT, "Shift"),
            (KeyModifiers::SUPER, "Super"),
            (KeyModifiers::HYPER, "Hyper"),
            (KeyModifiers::META, "Meta"),
        ] {
            if self.modifiers.contains(modifier) {
                write!(f, "{name}+")?;
            }
        }
        match self.code {
            KeyCode::Char(' ') => write!(f, "Space"),
            KeyCode::Char(c) => write!(f, "{c}"),
            KeyCode::F(n) => write!(f, "F{n}"),
            KeyCode::Enter => write!(f, "Enter"),
            KeyCode::Esc => write!(f, "Esc"),
            KeyCode::Tab => write!(f, "Tab"),
            KeyCode::Backspace => write!(f, "Backspace"),
            KeyCode::Delete => write!(f, "Delete"),
            KeyCode::Insert => write!(f, "Insert"),
            KeyCode::Home => write!(f, "Home"),
            KeyCode::End => write!(f, "End"),
            KeyCode::PageUp => write!(f, "PageUp"),
            KeyCode::PageDown => write!(f, "PageDown"),
            KeyCode::Left => write!(f, "Left"),
            KeyCode::Right => write!(f, "Right"),
            KeyCode::Up => write!(f, "Up"),
            KeyCode::Down => write!(f, "Down"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum KeySequenceToken {
    Chord(KeyChord),
    Leader,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeySequence(pub Vec<KeySequenceToken>);

impl KeySequence {
    pub fn new(chords: impl Into<Vec<KeyChord>>) -> Self {
        Self(chords.into().into_iter().map(KeySequenceToken::Chord).collect())
    }

    pub fn char(char: char) -> Self {
        Self(vec![KeySequenceToken::Chord(KeyChord {
            code: KeyCode::Char(char),
            modifiers: KeyModifiers::NONE,
        })])
    }

    pub fn parse(input: &str) -> Result<Self, ParseKeySequenceError> {
        let mut chords = Vec::new();
        for token in input.split_whitespace() {
            if token == "Leader" {
                chords.push(KeySequenceToken::Leader);
            } else {
                chords.push(KeySequenceToken::Chord(parse_key_chord(token)?));
            }
        }
        Ok(Self(chords))
    }

    pub fn chords_only(&self) -> Option<Vec<KeyChord>> {
        let mut chords = Vec::new();
        for token in &self.0 {
            match token {
                KeySequenceToken::Chord(chord) => chords.push(chord.clone()),
                KeySequenceToken::Leader => return None,
            }
        }
        Some(chords)
    }

    /// These keys, as a group's prefix, then `rest`.
    ///
    /// # Panics
    ///
    /// If both start with `Leader` and `rest` goes on: it was written in full by mistake.
    fn join(&self, rest: &Self) -> Self {
        let leads = |keys: &Self| keys.0.first() == Some(&KeySequenceToken::Leader);
        assert!(
            !(leads(self) && leads(rest) && rest.0.len() > 1),
            "'{rest}' is bound in the group '{self}', so write only the keys after '{self}'"
        );
        Self(self.0.iter().chain(&rest.0).cloned().collect())
    }

    pub fn expand_with_leader(&self, leader: &[KeyChord]) -> Vec<KeyChord> {
        let mut expanded = Vec::new();
        for token in &self.0 {
            match token {
                KeySequenceToken::Chord(chord) => expanded.push(chord.clone()),
                KeySequenceToken::Leader => expanded.extend_from_slice(leader),
            }
        }
        expanded
    }
}

impl std::fmt::Display for KeySequence {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut parts = Vec::with_capacity(self.0.len());
        for token in &self.0 {
            match token {
                KeySequenceToken::Leader => parts.push("Leader".to_string()),
                KeySequenceToken::Chord(chord) => parts.push(format_key_chord(chord)),
            }
        }
        write!(f, "{}", parts.join(" "))
    }
}

impl From<KeyChord> for KeySequence {
    fn from(value: KeyChord) -> Self {
        Self(vec![KeySequenceToken::Chord(value)])
    }
}

impl From<Vec<KeyChord>> for KeySequence {
    fn from(value: Vec<KeyChord>) -> Self {
        Self(value.into_iter().map(KeySequenceToken::Chord).collect())
    }
}

impl From<&[KeyChord]> for KeySequence {
    fn from(value: &[KeyChord]) -> Self {
        Self(value.iter().cloned().map(KeySequenceToken::Chord).collect())
    }
}

impl<const N: usize> From<[KeyChord; N]> for KeySequence {
    fn from(value: [KeyChord; N]) -> Self {
        Self(value.into_iter().map(KeySequenceToken::Chord).collect())
    }
}

impl From<&str> for KeySequence {
    fn from(value: &str) -> Self {
        Self::parse(value).unwrap_or_else(|e| panic!("Invalid key sequence {value:?}: {e}"))
    }
}

#[derive(Debug, Snafu)]
#[non_exhaustive]
pub enum ParseKeySequenceError {
    #[snafu(display("Invalid key chord: {token}"))]
    #[non_exhaustive]
    InvalidChord { token: String },

    #[snafu(display("Invalid key: {token}"))]
    #[non_exhaustive]
    InvalidKey { token: String },

    #[snafu(display("Invalid function key: {token}"))]
    #[non_exhaustive]
    InvalidFunctionKey { token: String },
}

/// An edit to a keymap layer named a binding that is not there.
#[derive(Debug, Snafu)]
#[non_exhaustive]
pub enum KeymapEditError {
    #[snafu(display("Keymap layer '{layer}' does not bind '{keys}' in {scope}"))]
    #[non_exhaustive]
    NotBound { layer: LayerId, keys: KeySequence, scope: &'static str },

    #[snafu(display("Keymap layer '{layer}' binds nothing under '{prefix}' in {scope}"))]
    #[non_exhaustive]
    EmptyGroup { layer: LayerId, prefix: KeySequence, scope: &'static str },
}

// Some control-key chords are collapsed by terminals into non-modified key codes, which makes
// them effectively unbindable (or indistinguishable from another key). Keep this list small and
// warn early so users are not surprised when a binding never fires.
pub fn dangerous_chord_reason(chord: &KeyChord) -> Option<&'static str> {
    if !chord.modifiers.contains(KeyModifiers::CONTROL) {
        return None;
    }

    match chord.code {
        KeyCode::Char('j') | KeyCode::Char('J') => Some("Ctrl+J is often normalized to Enter."),
        KeyCode::Char('m') | KeyCode::Char('M') => Some("Ctrl+M is often normalized to Enter."),
        KeyCode::Char('i') | KeyCode::Char('I') => Some("Ctrl+I is often normalized to Tab."),
        KeyCode::Char('h') | KeyCode::Char('H') => Some("Ctrl+H is often normalized to Backspace."),
        KeyCode::Char('[') => Some("Ctrl+[ is often normalized to Esc."),
        KeyCode::Char(' ') => Some("Ctrl+Space is often normalized to NUL."),
        KeyCode::Char('?') => Some("Ctrl+? is often normalized to Delete."),
        _ => None,
    }
}

pub fn default_leader_sequence() -> KeySequence {
    KeySequence::from(KeyChord { code: KeyCode::Char('k'), modifiers: KeyModifiers::CONTROL })
}

fn parse_key_chord(token: &str) -> Result<KeyChord, ParseKeySequenceError> {
    let mut modifiers = KeyModifiers::empty();
    let mut parts = token.split('+').peekable();

    let mut key_part: Option<&str> = None;
    while let Some(part) = parts.next() {
        let part = part.trim();
        if part.is_empty() {
            return Err(ParseKeySequenceError::InvalidChord { token: token.to_string() });
        }
        if parts.peek().is_none() {
            key_part = Some(part);
            break;
        }

        let modifier = match part {
            "Ctrl" => KeyModifiers::CONTROL,
            "Alt" => KeyModifiers::ALT,
            "Shift" => KeyModifiers::SHIFT,
            "Super" => KeyModifiers::SUPER,
            "Hyper" => KeyModifiers::HYPER,
            "Meta" => KeyModifiers::META,
            _ => return Err(ParseKeySequenceError::InvalidChord { token: token.to_string() }),
        };

        if modifiers.contains(modifier) {
            return Err(ParseKeySequenceError::InvalidChord { token: token.to_string() });
        }
        modifiers |= modifier;
    }

    let Some(key_part) = key_part else {
        return Err(ParseKeySequenceError::InvalidChord { token: token.to_string() });
    };
    if key_part.trim().is_empty() {
        return Err(ParseKeySequenceError::InvalidChord { token: token.to_string() });
    }

    let code = parse_key_code(key_part)?;
    if matches!(code, KeyCode::Char(_)) && modifiers.contains(KeyModifiers::SHIFT) {
        return Err(ParseKeySequenceError::InvalidChord { token: token.to_string() });
    }
    Ok(KeyChord { code, modifiers })
}

fn parse_key_code(token: &str) -> Result<KeyCode, ParseKeySequenceError> {
    let normalized = token.trim();
    if normalized.is_empty() {
        return Err(ParseKeySequenceError::InvalidKey { token: token.to_string() });
    }

    let code = match normalized {
        "Enter" => KeyCode::Enter,
        "Esc" => KeyCode::Esc,
        "Tab" => KeyCode::Tab,
        "Backspace" => KeyCode::Backspace,
        "Delete" => KeyCode::Delete,
        "Insert" => KeyCode::Insert,
        "Home" => KeyCode::Home,
        "End" => KeyCode::End,
        "PageUp" => KeyCode::PageUp,
        "PageDown" => KeyCode::PageDown,
        "Left" => KeyCode::Left,
        "Right" => KeyCode::Right,
        "Up" => KeyCode::Up,
        "Down" => KeyCode::Down,
        "Space" => KeyCode::Char(' '),
        _ => {
            // `F` followed by digits is a function key (`F5`); a bare `F` (or
            // `F` + non-digits) falls through to the single-char branch so the
            // character `F` stays bindable.
            if let Some(rest) = normalized.strip_prefix('F')
                && !rest.is_empty()
                && rest.bytes().all(|b| b.is_ascii_digit())
            {
                let n = rest.parse::<u8>().map_err(|_| {
                    ParseKeySequenceError::InvalidFunctionKey { token: token.to_string() }
                })?;
                if !(1..=24).contains(&n) {
                    return Err(ParseKeySequenceError::InvalidFunctionKey {
                        token: token.to_string(),
                    });
                }
                return Ok(KeyCode::F(n));
            }

            let mut chars = normalized.chars();
            let Some(ch) = chars.next() else {
                return Err(ParseKeySequenceError::InvalidKey { token: token.to_string() });
            };
            if chars.next().is_some() {
                return Err(ParseKeySequenceError::InvalidKey { token: token.to_string() });
            }
            KeyCode::Char(ch)
        }
    };

    Ok(code)
}

fn format_key_chord(chord: &KeyChord) -> String {
    let mut parts: Vec<String> = Vec::new();
    if chord.modifiers.contains(KeyModifiers::CONTROL) {
        parts.push("Ctrl".to_string());
    }
    if chord.modifiers.contains(KeyModifiers::ALT) {
        parts.push("Alt".to_string());
    }
    if chord.modifiers.contains(KeyModifiers::SHIFT) {
        parts.push("Shift".to_string());
    }
    if chord.modifiers.contains(KeyModifiers::SUPER) {
        parts.push("Super".to_string());
    }
    if chord.modifiers.contains(KeyModifiers::HYPER) {
        parts.push("Hyper".to_string());
    }
    if chord.modifiers.contains(KeyModifiers::META) {
        parts.push("Meta".to_string());
    }
    parts.push(format_key_code(&chord.code));
    parts.join("+")
}

fn format_key_code(code: &KeyCode) -> String {
    match code {
        KeyCode::Enter => "Enter".to_string(),
        KeyCode::Esc => "Esc".to_string(),
        KeyCode::Tab => "Tab".to_string(),
        KeyCode::Backspace => "Backspace".to_string(),
        KeyCode::Delete => "Delete".to_string(),
        KeyCode::Insert => "Insert".to_string(),
        KeyCode::Home => "Home".to_string(),
        KeyCode::End => "End".to_string(),
        KeyCode::PageUp => "PageUp".to_string(),
        KeyCode::PageDown => "PageDown".to_string(),
        KeyCode::Left => "Left".to_string(),
        KeyCode::Right => "Right".to_string(),
        KeyCode::Up => "Up".to_string(),
        KeyCode::Down => "Down".to_string(),
        KeyCode::F(n) => format!("F{n}"),
        KeyCode::Char(' ') => "Space".to_string(),
        KeyCode::Char(ch) => ch.to_string(),
    }
}
/// Which bindings are live together: a widget type's in one of its modes, or an attachment type's.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KeyScope {
    Mode { widget_type: TypeId, mode: ModeId },
    Attachment { attachment_type: TypeId, title: &'static str },
}

impl KeyScope {
    pub fn title(&self) -> &'static str {
        match self {
            Self::Mode { mode, .. } => mode.title(),
            Self::Attachment { title, .. } => title,
        }
    }
}

/// What `bind::<Self>()` binds in: a mode, through `register_mode!`, or an [`Attachment`].
pub trait BindingScope: ScopeOf {}

/// The scope behind a [`BindingScope`]; implemented by `register_mode!` and for attachments.
#[doc(hidden)]
pub trait ScopeOf: 'static {
    fn key_scope() -> KeyScope;
}

impl<A: Attachment> BindingScope for A {}

impl<A: Attachment> ScopeOf for A {
    fn key_scope() -> KeyScope {
        KeyScope::Attachment { attachment_type: TypeId::of::<A>(), title: A::TITLE }
    }
}

#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Binding {
    pub scope: KeyScope,
    pub sequence: KeySequence,
    /// What this binding is called in place of its action's title.
    pub title: Option<Tendril>,
    pub invocation: BindingInvocation,
}

impl Binding {
    #[doc(hidden)]
    pub fn new(scope: KeyScope, sequence: KeySequence, invocation: BindingInvocation) -> Self {
        Self { scope, sequence, title: None, invocation }
    }

    /// What to call this binding: its own title, else its action's.
    pub fn title_in<'a>(&'a self, actions: &'a ActionRegistry) -> &'a str {
        if let Some(title) = &self.title {
            return title;
        }
        match &self.invocation {
            BindingInvocation::Action(invocation) => {
                let id = invocation.action();
                actions.get(&id).map_or(id.as_str(), |action| action.metadata.title.as_str())
            }
            BindingInvocation::Inline(_) => INLINE_TITLE,
        }
    }
}

#[derive(Clone)]
pub enum ParamsSource {
    Unit,
    Static(Arc<dyn std::any::Any + Send + Sync>),
}

impl ParamsSource {
    /// `Unit` for `()`, so every unit-params binding reads the same.
    pub fn static_value<T: Send + Sync + 'static>(value: T) -> Self {
        if TypeId::of::<T>() == TypeId::of::<()>() {
            return Self::Unit;
        }
        Self::Static(Arc::new(value))
    }
}

#[derive(Clone)]
#[non_exhaustive]
pub enum BindingInvocation {
    Action(ActionInvocation),
    Inline(InlineActionHandler),
}

impl std::fmt::Debug for BindingInvocation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Action(invocation) => {
                f.debug_tuple("BindingInvocation::Action").field(invocation).finish()
            }
            Self::Inline(_) => f.write_str("BindingInvocation::Inline(..)"),
        }
    }
}

impl std::fmt::Debug for ParamsSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unit => f.write_str("ParamsSource::Unit"),
            Self::Static(_) => f.write_str("ParamsSource::Static(..)"),
        }
    }
}

impl ParamsSource {
    pub fn evaluate(&self) -> Arc<dyn std::any::Any + Send + Sync> {
        match self {
            Self::Unit => Arc::new(()),
            Self::Static(params) => Arc::clone(params),
        }
    }
}

#[derive(Debug, Clone)]
pub struct KeymapLayer {
    pub(crate) id: LayerId,
    pub(crate) priority: i32,
    pub(crate) ordinal: u64,
    pub(crate) bindings: Vec<Binding>,
    groups: Vec<KeyGroup>,
    /// The plugin whose default keys these are.
    owner: Option<TypeId>,
}

#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub enum KeymapMatch<'a> {
    NoMatch,
    Prefix,
    Exact { invocation: &'a BindingInvocation },
    ExactAndPrefix { invocation: &'a BindingInvocation },
}

/// The priority of every plugin's default keys. Between plugins, the one added later wins.
const DEFAULT_KEYS_PRIORITY: i32 = 0;

pub struct KeymapRegistry {
    next_ordinal: u64,
    layers: Vec<KeymapLayer>,
    leader: Vec<KeyChord>,
}

impl KeymapRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push_layer(&mut self, id: LayerId, priority: i32) -> &mut KeymapLayer {
        let ordinal = self.next_ordinal;
        self.next_ordinal = self.next_ordinal.wrapping_add(1);
        self.layers.push(KeymapLayer {
            id,
            priority,
            ordinal,
            bindings: Vec::new(),
            groups: Vec::new(),
            owner: None,
        });
        self.layers.last_mut().expect("just pushed")
    }

    /// The layer of `P`'s default keys, created empty the first time.
    #[doc(hidden)]
    pub fn default_keys<P: Plugin>(&mut self) -> &mut KeymapLayer {
        let owner = TypeId::of::<P>();
        if let Some(at) = self.layers.iter().position(|layer| layer.owner == Some(owner)) {
            return &mut self.layers[at];
        }
        let path = type_name::<P>();
        let krate = path.split("::").next().unwrap_or(path);
        let layer =
            self.push_layer(LayerId::new(format!("{krate}.defaults")), DEFAULT_KEYS_PRIORITY);
        layer.owner = Some(owner);
        layer
    }

    pub fn layers(&self) -> &[KeymapLayer] {
        &self.layers
    }

    pub fn set_leader(&mut self, leader: KeySequence) {
        let Some(chords) = leader.chords_only() else {
            warn!("Leader sequence cannot include the Leader token; keeping existing leader.");
            return;
        };

        for chord in &chords {
            if let Some(reason) = dangerous_chord_reason(chord) {
                warn!(chord = ?chord, "{reason}");
            }
        }

        self.leader = chords;
    }

    pub fn build_trie_for_widget_and_mode<T: Renderable>(&self, mode: &ModeId) -> KeymapTrie {
        self.build_trie(KeyScope::Mode { widget_type: TypeId::of::<T>(), mode: *mode })
    }

    pub fn build_trie(&self, scope: KeyScope) -> KeymapTrie {
        let mut layers: Vec<&KeymapLayer> = self.layers.iter().collect();
        layers.sort_by(|a, b| binding_precedence_cmp(a, b));

        let mut trie = KeymapTrie::default();
        for layer in &layers {
            for binding in &layer.bindings {
                if binding.scope != scope {
                    continue;
                }
                let sequence = binding.sequence.expand_with_leader(&self.leader);
                trie.insert(&sequence, binding.clone());
            }
        }
        // Titles go on last, as one with no keys under its prefix is dropped.
        for group in layers.iter().flat_map(|layer| &layer.groups) {
            if group.scope == scope {
                trie.set_title(&group.prefix.expand_with_leader(&self.leader), &group.title);
            }
        }

        trie
    }
}

impl Default for KeymapRegistry {
    fn default() -> Self {
        let leader = default_leader_sequence()
            .chords_only()
            .expect("default leader sequence has no Leader token");
        Self { next_ordinal: 0, layers: Vec::new(), leader }
    }
}

pub struct KeyBindingBuilder<'a, M: BindingScope> {
    layer: &'a mut KeymapLayer,
    /// What the keys go after: the prefix of the group they are bound in, or nothing.
    prefix: KeySequence,
    _marker: std::marker::PhantomData<M>,
}

impl<'a, M: BindingScope> KeyBindingBuilder<'a, M> {
    /// Binds `A` with its default params.
    pub fn action<A>(self) -> UnkeyedBinding<'a>
    where
        A: Action,
        A::Params: Default,
        A::Target: BindsIn<M, A>,
    {
        self.action_with::<A>(A::Params::default())
    }

    /// Binds `A` with `params`.
    pub fn action_with<A>(self, params: impl Into<A::Params>) -> UnkeyedBinding<'a>
    where
        A: Action,
        A::Target: BindsIn<M, A>,
    {
        self.invoking(BindingInvocation::Action(ActionInvocation::new(
            ActionId::of::<A>(),
            ParamsSource::static_value(params.into()),
            Some(WidgetDispatch::Focused),
        )))
    }

    /// Binds code. Give it a [`title`](UnkeyedBinding::title), as it has none of its own.
    pub fn func<F>(self, f: F) -> UnkeyedBinding<'a>
    where
        F: for<'c> Fn(&mut CtxMut<'c, InWindow>) -> anyhow::Result<()> + Send + Sync + 'static,
    {
        self.invoking(BindingInvocation::Inline(Arc::new(f)))
    }

    fn invoking(self, invocation: BindingInvocation) -> UnkeyedBinding<'a> {
        let binding = Binding::new(M::key_scope(), self.prefix, invocation);
        UnkeyedBinding { layer: self.layer, binding }
    }
}

/// What to run, still to be given its keys.
#[must_use = "nothing is bound until `keys`"]
pub struct UnkeyedBinding<'a> {
    layer: &'a mut KeymapLayer,
    /// Its sequence is the prefix of the group it is bound in, until `keys` completes it.
    binding: Binding,
}

impl UnkeyedBinding<'_> {
    /// Calls this binding `title` where bindings are listed, in place of its action's own title.
    pub fn title(mut self, title: impl Into<Tendril>) -> Self {
        self.binding.title = Some(title.into());
        self
    }

    /// Binds it to `sequence`, which goes after the group's prefix when bound in one.
    ///
    /// # Panics
    ///
    /// If a string is not a valid sequence, or is written in full, from `Leader`, in a group whose
    /// prefix starts with it.
    pub fn keys(mut self, sequence: impl Into<KeySequence>) {
        self.binding.sequence = self.binding.sequence.join(&sequence.into());
        self.layer.bindings.push(self.binding);
    }
}

/// An action target whose actions can be bound in scope `M`: a plugin action anywhere, a widget
/// action in a mode it is registered in, an attachment action on its attachment.
pub trait BindsIn<M: BindingScope, A: Action>: TargetSealed {}

impl<M, A, P> BindsIn<M, A> for PluginTarget<P>
where
    M: BindingScope,
    P: crate::plugin::Plugin,
    A: Action<Target = PluginTarget<P>>,
{
}

impl<M, A> BindsIn<M, A> for crate::action::WidgetTarget<M::Widget>
where
    M: Mode + BindingScope,
    A: Action<Target = crate::action::WidgetTarget<M::Widget>> + WidgetActionIn<M>,
{
}

impl<T, A> BindsIn<T, A> for AttachmentTarget<T>
where
    T: Attachment,
    A: Action<Target = AttachmentTarget<T>>,
{
}

impl KeymapLayer {
    pub fn id(&self) -> &LayerId {
        &self.id
    }

    pub fn priority(&self) -> i32 {
        self.priority
    }

    pub fn bindings(&self) -> &[Binding] {
        &self.bindings
    }

    #[doc(hidden)]
    pub fn push_binding(&mut self, binding: Binding) {
        self.bindings.push(binding);
    }

    /// Binds keys in `M`, written in full.
    pub fn bind<M: BindingScope>(&mut self) -> KeyBindingBuilder<'_, M> {
        KeyBindingBuilder {
            layer: self,
            prefix: KeySequence(Vec::new()),
            _marker: std::marker::PhantomData,
        }
    }

    /// The group of keys under `prefix` in `M`, to title it or bind keys in it.
    ///
    /// Groups are open: a binding under the prefix is in the group whichever layer makes it, and
    /// whether it is made here or in full with [`bind`](Self::bind). Where layers give a group
    /// different titles, the precedence of bindings decides.
    ///
    /// ```
    /// # use keydo_core::keymap::BindingScope;
    /// # use keydo_core::keymap::KeymapLayer;
    /// # fn bind<Normal: BindingScope>(layer: &mut KeymapLayer) {
    /// let mut git = layer.group::<Normal>("Leader g").title("Git");
    /// git.func(|_ctx| Ok(())).title("Fetch").keys("f"); // `Leader g f`
    ///
    /// let mut main = git.group("m").title("Against main");
    /// main.func(|_ctx| Ok(())).title("Log").keys("l"); // `Leader g m l`
    ///
    /// # }
    /// ```
    #[must_use]
    pub fn group<M: BindingScope>(
        &mut self,
        prefix: impl Into<KeySequence>,
    ) -> KeyGroupBuilder<'_, M> {
        KeyGroupBuilder::new(self, prefix.into())
    }

    /// Removes this layer's binding of `sequence` in `M`. Other layers keep theirs.
    ///
    /// Write the keys as the layer does: `Leader f` does not match `Space f`, even when the leader
    /// is `Space`.
    pub fn unbind<M: BindingScope>(
        &mut self,
        sequence: impl Into<KeySequence>,
    ) -> Result<&mut Self, KeymapEditError> {
        let scope = M::key_scope();
        let keys = sequence.into();
        let before = self.bindings.len();
        self.bindings.retain(|binding| binding.scope != scope || binding.sequence != keys);
        if self.bindings.len() == before {
            return NotBoundSnafu { layer: self.id.clone(), keys, scope: scope.title() }.fail();
        }
        Ok(self)
    }

    /// Removes this layer's bindings under `prefix` in `M`, and its titles for the groups there.
    /// Other layers keep theirs, and a binding of `prefix` itself stays.
    ///
    /// Write the prefix as the layer does, as for [`unbind`](Self::unbind).
    pub fn unbind_group<M: BindingScope>(
        &mut self,
        prefix: impl Into<KeySequence>,
    ) -> Result<&mut Self, KeymapEditError> {
        let scope = M::key_scope();
        let prefix = prefix.into();
        let under = |keys: &KeySequence| keys.0.starts_with(&prefix.0);
        let before = self.bindings.len() + self.groups.len();
        self.bindings.retain(|Binding { scope: bound, sequence, .. }| {
            *bound != scope || *sequence == prefix || !under(sequence)
        });
        self.groups.retain(|group| group.scope != scope || !under(&group.prefix));
        if self.bindings.len() + self.groups.len() == before {
            return EmptyGroupSnafu { layer: self.id.clone(), prefix, scope: scope.title() }.fail();
        }
        Ok(self)
    }

    /// Removes every binding and group title this layer has in `M`, if any.
    pub fn clear<M: BindingScope>(&mut self) -> &mut Self {
        let scope = M::key_scope();
        self.bindings.retain(|binding| binding.scope != scope);
        self.groups.retain(|group| group.scope != scope);
        self
    }

    /// Removes every binding and group title in this layer, in every mode.
    ///
    /// For a plugin with its own widget, that includes the keys that accept and close it. To free
    /// only the editor's keys, use [`clear`](Self::clear).
    pub fn clear_all(&mut self) -> &mut Self {
        self.bindings.clear();
        self.groups.clear();
        self
    }
}
fn binding_precedence_cmp(a: &KeymapLayer, b: &KeymapLayer) -> Ordering {
    match a.priority.cmp(&b.priority) {
        Ordering::Equal => a.ordinal.cmp(&b.ordinal),
        other => other,
    }
}

#[derive(Default)]
struct TrieNode {
    binding: Option<Binding>,
    /// The title of the group of keys below. Kept only while there are some.
    title: Option<Tendril>,
    children: AHashMap<KeyChord, TrieNode>,
}

#[derive(Default)]
pub struct KeymapTrie {
    root: TrieNode,
}

impl KeymapTrie {
    /// Binds `chords`, which are the binding's sequence with the leader's own keys in place of
    /// `Leader`.
    pub(crate) fn insert(&mut self, chords: &[KeyChord], binding: Binding) {
        let mut node = &mut self.root;
        for chord in chords {
            node = node.children.entry(chord.clone()).or_default();
        }
        node.binding = Some(binding);
    }

    /// Titles the group under `prefix`. Does nothing when no key is bound there, so that a title
    /// never makes a key wait for another.
    fn set_title(&mut self, prefix: &[KeyChord], title: &Tendril) {
        let mut node = &mut self.root;
        for chord in prefix {
            let Some(next) = node.children.get_mut(chord) else { return };
            node = next;
        }
        if !node.children.is_empty() {
            node.title = Some(title.clone());
        }
    }

    /// Lays `top` over this trie: its bindings win, and its leaves cut off longer sequences
    /// through them.
    pub(crate) fn merge_over(&mut self, top: KeymapTrie) {
        fn merge(base: &mut TrieNode, top: TrieNode) {
            if let Some(binding) = top.binding {
                base.binding = Some(binding);
                if top.children.is_empty() {
                    base.children.clear();
                    base.title = None;
                }
            }
            if top.title.is_some() {
                base.title = top.title;
            }
            for (chord, child) in top.children {
                merge(base.children.entry(chord).or_default(), child);
            }
        }
        merge(&mut self.root, top.root);
    }

    /// Retargets every focused-widget action bound here at `target`. Inline bindings are
    /// left alone.
    pub(crate) fn pin_to(&mut self, target: WidgetDispatch) {
        let mut stack = vec![&mut self.root];
        while let Some(node) = stack.pop() {
            if let Some(Binding { invocation: BindingInvocation::Action(invocation), .. }) =
                &mut node.binding
                && matches!(invocation.dispatch(), Some(WidgetDispatch::Focused))
            {
                invocation.set_dispatch(Some(target));
            }
            stack.extend(node.children.values_mut());
        }
    }

    pub fn flatten(&self) -> Vec<(Vec<KeyChord>, Binding)> {
        let mut flat = vec![];
        let mut stack: Vec<(Vec<KeyChord>, &TrieNode)> = vec![(vec![], &self.root)];

        while let Some((prefix, item)) = stack.pop() {
            if let Some(binding) = &item.binding {
                flat.push((prefix.clone(), binding.clone()));
            }
            for (chord, node) in &item.children {
                stack.push((prefix.clone().into_iter().chain([chord.clone()]).collect(), node));
            }
        }

        flat
    }

    pub fn match_keys<'a>(&'a self, prefix: &[KeyChord]) -> KeymapMatch<'a> {
        let Some(node) = self.node(prefix) else { return KeymapMatch::NoMatch };

        let has_children = !node.children.is_empty();
        match node.binding.as_ref().map(|binding| &binding.invocation) {
            None if has_children => KeymapMatch::Prefix,
            None => KeymapMatch::NoMatch,
            Some(invocation) if has_children => KeymapMatch::ExactAndPrefix { invocation },
            Some(invocation) => KeymapMatch::Exact { invocation },
        }
    }

    /// The keys that can follow `prefix`, or `None` when none can.
    pub fn continuations(&self, prefix: &[KeyChord]) -> Option<KeyContinuations> {
        let node = self.node(prefix)?;
        if node.children.is_empty() {
            return None;
        }
        let mut keys: Vec<KeyContinuation> = node
            .children
            .iter()
            .map(|(chord, child)| KeyContinuation {
                chord: chord.clone(),
                binding: child.binding.clone(),
                group: (!child.children.is_empty()).then(|| ContinuedGroup {
                    title: child.title.clone(),
                    key_count: child.children.len(),
                }),
            })
            .collect();
        keys.sort_by_cached_key(|key| continuation::sort_key(&key.chord));
        Some(KeyContinuations { typed: prefix.to_vec(), title: node.title.clone(), keys })
    }

    fn node(&self, prefix: &[KeyChord]) -> Option<&TrieNode> {
        prefix.iter().try_fold(&self.root, |node, chord| node.children.get(chord))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::Action;
    use crate::action::PluginTarget;
    use crate::action::registry::ActionRegistryBuilder;
    use crate::plugin::Plugin;
    use crate::tui::widget::WidgetId;
    use crate::tui::widget::editor::Editor;
    use crate::window::FocusId;

    fn chords(keys: &str) -> Vec<KeyChord> {
        keys.chars()
            .map(|c| KeyChord { code: KeyCode::Char(c), modifiers: KeyModifiers::empty() })
            .collect()
    }

    fn action(id: &'static str) -> Binding {
        let invocation = BindingInvocation::Action(ActionInvocation::new(
            ActionId::new(id),
            ParamsSource::Unit,
            Some(WidgetDispatch::Focused),
        ));
        Binding::new(First::key_scope(), KeySequence::new([]), invocation)
    }

    fn trie_of(bindings: &[(&str, &'static str)]) -> KeymapTrie {
        let mut trie = KeymapTrie::default();
        for (keys, id) in bindings {
            trie.insert(&chords(keys), action(id));
        }
        trie
    }

    /// The action `keys` fires in `trie`, and whether it waits to see if a longer one follows.
    fn fires(trie: &KeymapTrie, keys: &str) -> Option<(&'static str, bool)> {
        let (invocation, waits) = match trie.match_keys(&chords(keys)) {
            KeymapMatch::Exact { invocation } => (invocation, false),
            KeymapMatch::ExactAndPrefix { invocation } => (invocation, true),
            _ => return None,
        };
        let BindingInvocation::Action(invocation) = invocation else { return None };
        Some((invocation.action().as_str(), waits))
    }

    #[test]
    fn a_binding_laid_over_takes_the_keys() {
        let mut trie = trie_of(&[("j", "below.j"), ("x", "below.x")]);
        trie.merge_over(trie_of(&[("j", "top.j")]));

        assert_eq!(fires(&trie, "j"), Some(("top.j", false)));
        assert_eq!(fires(&trie, "x"), Some(("below.x", false)), "the rest are untouched");
    }

    #[test]
    fn a_binding_laid_over_cuts_off_longer_sequences_through_it() {
        let mut trie = trie_of(&[("gg", "below.gg"), ("ge", "below.ge")]);
        trie.merge_over(trie_of(&[("g", "top.g")]));

        assert_eq!(fires(&trie, "g"), Some(("top.g", false)), "g fires without waiting");
        assert!(fires(&trie, "gg").is_none());
    }

    #[test]
    fn a_sequence_laid_over_a_binding_makes_it_wait() {
        let mut trie = trie_of(&[("g", "below.g")]);
        trie.merge_over(trie_of(&[("gg", "top.gg")]));

        assert_eq!(fires(&trie, "g"), Some(("below.g", true)));
        assert_eq!(fires(&trie, "gg"), Some(("top.gg", false)));
    }

    struct TestPlugin;

    impl Plugin for TestPlugin {
        type Requires = ();
    }

    struct OtherPlugin;

    impl Plugin for OtherPlugin {
        type Requires = ();
    }

    struct First;

    impl Attachment for First {
        const TITLE: &'static str = "First";
        type Widget = Editor;
    }

    struct Second;

    impl Attachment for Second {
        const TITLE: &'static str = "Second";
        type Widget = Editor;
    }

    /// `g d` and `g n` in `First`, and `g d` in `Second`.
    fn defaults() -> KeymapRegistry {
        let mut keymaps = KeymapRegistry::new();
        let layer = keymaps.default_keys::<TestPlugin>();
        layer.bind::<First>().func(|_| Ok(())).keys("g d");
        layer.bind::<First>().func(|_| Ok(())).keys("g n");
        layer.bind::<Second>().func(|_| Ok(())).keys("g d");
        keymaps
    }

    fn bound<M: BindingScope>(keymaps: &KeymapRegistry) -> Vec<String> {
        let bindings = keymaps.layers().iter().flat_map(KeymapLayer::bindings);
        bindings
            .filter(|binding| binding.scope == M::key_scope())
            .map(|binding| binding.sequence.to_string())
            .collect()
    }

    #[test]
    fn unbind_removes_one_binding_from_one_mode() {
        let mut keymaps = defaults();
        keymaps.default_keys::<TestPlugin>().unbind::<First>("g d").unwrap();

        assert_eq!(bound::<First>(&keymaps), ["g n"]);
        assert_eq!(bound::<Second>(&keymaps), ["g d"]);
    }

    #[test]
    fn unbinding_keys_that_are_not_bound_is_an_error() {
        let mut keymaps = defaults();
        let layer = keymaps.default_keys::<TestPlugin>();

        let error = layer.unbind::<Second>("g n").expect_err("only First binds g n");
        assert_eq!(
            error.to_string(),
            "Keymap layer 'keydo_core.defaults' does not bind 'g n' in Second"
        );
    }

    #[test]
    fn clear_empties_one_mode_and_frees_its_prefixes() {
        let mut keymaps = defaults();
        keymaps.default_keys::<TestPlugin>().clear::<First>();
        keymaps.push_layer(LayerId::new("user"), 100).bind::<First>().func(|_| Ok(())).keys("g");

        let trie = keymaps.build_trie(First::key_scope());
        assert!(matches!(trie.match_keys(&chords("g")), KeymapMatch::Exact { .. }));
        assert_eq!(bound::<Second>(&keymaps), ["g d"]);
    }

    #[test]
    fn clear_all_empties_every_mode_of_one_layer() {
        let mut keymaps = defaults();
        let other = keymaps.push_layer(LayerId::new("other"), 0);
        other.bind::<First>().func(|_| Ok(())).keys("x");
        keymaps.default_keys::<TestPlugin>().clear_all();

        assert_eq!(bound::<First>(&keymaps), ["x"]);
        assert!(bound::<Second>(&keymaps).is_empty());
    }

    #[test]
    fn each_plugin_has_one_layer_of_default_keys() {
        let mut keymaps = defaults();
        keymaps.default_keys::<OtherPlugin>().bind::<First>().func(|_| Ok(())).keys("x");

        assert_eq!(keymaps.default_keys::<TestPlugin>().bindings().len(), 3);
        assert_eq!(keymaps.default_keys::<OtherPlugin>().bindings().len(), 1);
        assert_eq!(keymaps.layers().len(), 2);
    }

    #[test]
    fn unit_params_bind_as_unit() {
        assert!(matches!(ParamsSource::static_value(()), ParamsSource::Unit));
        assert!(matches!(ParamsSource::static_value(3u16), ParamsSource::Static(_)));
    }

    #[test]
    fn pinning_aims_every_widget_action_at_one_widget() {
        let mut trie = trie_of(&[("j", "a"), ("gg", "b")]);
        trie.pin_to(WidgetDispatch::Widget(FocusId::new(WidgetId::from_raw(42))));

        let pinned = FocusId::new(WidgetId::from_raw(42));
        for (_, binding) in trie.flatten() {
            let BindingInvocation::Action(invocation) = binding.invocation else {
                panic!("an action")
            };
            assert!(
                matches!(invocation.dispatch(), Some(WidgetDispatch::Widget(id)) if id == pinned),
                "{:?} still targets {:?}",
                invocation.action(),
                invocation.dispatch()
            );
        }
    }

    #[test]
    fn parse_key_chord_with_modifiers() {
        let chord = parse_key_chord("Ctrl+Alt+Shift+Tab").expect("chord parses");
        assert_eq!(chord.code, KeyCode::Tab);
        assert!(chord.modifiers.contains(KeyModifiers::CONTROL));
        assert!(chord.modifiers.contains(KeyModifiers::ALT));
        assert!(chord.modifiers.contains(KeyModifiers::SHIFT));
    }

    #[test]
    fn key_chord_display_round_trips_through_parse() {
        for token in ["g", "W", "Ctrl+u", "Ctrl+Alt+Tab", "PageUp", "Space", "F5", "|"] {
            let chord = parse_key_chord(token).expect("chord parses");
            assert_eq!(chord.to_string(), token);
            assert_eq!(parse_key_chord(&chord.to_string()).unwrap(), chord);
        }
    }

    #[test]
    fn shift_tab_from_the_terminal_matches_a_shift_tab_binding() {
        // Terminals send BackTab, some with SHIFT set and some without.
        for modifiers in
            [crossterm::event::KeyModifiers::SHIFT, crossterm::event::KeyModifiers::NONE]
        {
            let event =
                crossterm::event::KeyEvent::new(crossterm::event::KeyCode::BackTab, modifiers);
            let pressed = KeyChord::from_crossterm(&event).expect("a press");
            assert_eq!(pressed, parse_key_chord("Shift+Tab").expect("chord parses"));
        }
    }

    #[test]
    fn parse_key_chord_rejects_unknown_modifier() {
        let err = parse_key_chord("Unknown+A").expect_err("reject unknown modifier");
        assert!(matches!(err, ParseKeySequenceError::InvalidChord { .. }));
    }

    #[test]
    fn parse_key_chord_rejects_duplicate_modifier() {
        let err = parse_key_chord("Ctrl+Ctrl+A").expect_err("reject duplicate modifier");
        assert!(matches!(err, ParseKeySequenceError::InvalidChord { .. }));
    }

    #[test]
    fn parse_key_chord_rejects_shift_character() {
        let err = parse_key_chord("Shift+K").expect_err("reject shift character");
        assert!(matches!(err, ParseKeySequenceError::InvalidChord { .. }));
    }

    #[test]
    fn parse_key_chord_allows_extended_modifiers() {
        let chord = parse_key_chord("Ctrl+Super+Hyper+Meta+Tab").expect("chord parses");
        assert_eq!(chord.code, KeyCode::Tab);
        assert!(chord.modifiers.contains(KeyModifiers::CONTROL));
        assert!(chord.modifiers.contains(KeyModifiers::SUPER));
        assert!(chord.modifiers.contains(KeyModifiers::HYPER));
        assert!(chord.modifiers.contains(KeyModifiers::META));
    }

    #[test]
    fn parse_key_sequence_with_leader() {
        let sequence = KeySequence::parse("Leader k").expect("sequence parses");
        assert!(matches!(sequence.0[0], KeySequenceToken::Leader));
        match &sequence.0[1] {
            KeySequenceToken::Chord(chord) => {
                assert_eq!(chord.code, KeyCode::Char('k'));
                assert!(chord.modifiers.is_empty());
            }
            _ => panic!("expected chord token"),
        }
        assert!(sequence.chords_only().is_none());
    }

    #[test]
    fn parse_key_code_special_keys() {
        let cases = [
            ("Enter", KeyCode::Enter),
            ("Esc", KeyCode::Esc),
            ("Tab", KeyCode::Tab),
            ("Backspace", KeyCode::Backspace),
            ("Delete", KeyCode::Delete),
            ("Insert", KeyCode::Insert),
            ("Home", KeyCode::Home),
            ("End", KeyCode::End),
            ("PageUp", KeyCode::PageUp),
            ("PageDown", KeyCode::PageDown),
            ("Left", KeyCode::Left),
            ("Right", KeyCode::Right),
            ("Up", KeyCode::Up),
            ("Down", KeyCode::Down),
            ("Space", KeyCode::Char(' ')),
        ];

        for (input, expected) in cases {
            let code = parse_key_code(input).expect("special key parses");
            assert_eq!(code, expected);
        }
    }

    #[test]
    fn parse_key_code_function_keys() {
        assert_eq!(parse_key_code("F1").unwrap(), KeyCode::F(1));
        assert_eq!(parse_key_code("F24").unwrap(), KeyCode::F(24));
        assert!(matches!(
            parse_key_code("F0"),
            Err(ParseKeySequenceError::InvalidFunctionKey { .. })
        ));
        assert!(matches!(
            parse_key_code("F25"),
            Err(ParseKeySequenceError::InvalidFunctionKey { .. })
        ));
        assert!(matches!(parse_key_code("f1"), Err(ParseKeySequenceError::InvalidKey { .. })));
        // A bare `F` is the character, not a function key.
        assert_eq!(parse_key_code("F").unwrap(), KeyCode::Char('F'));
        assert!(matches!(parse_key_code("Fx"), Err(ParseKeySequenceError::InvalidKey { .. })));
    }

    #[test]
    fn parse_key_code_rejects_aliases() {
        assert!(matches!(parse_key_code("Escape"), Err(ParseKeySequenceError::InvalidKey { .. })));
        assert!(matches!(parse_key_code("Return"), Err(ParseKeySequenceError::InvalidKey { .. })));
        assert!(matches!(parse_key_code("PgUp"), Err(ParseKeySequenceError::InvalidKey { .. })));
    }

    #[test]
    fn parse_key_code_single_character() {
        assert_eq!(parse_key_code("a").unwrap(), KeyCode::Char('a'));
        assert_eq!(parse_key_code("Z").unwrap(), KeyCode::Char('Z'));
        assert!(matches!(parse_key_code("ab"), Err(ParseKeySequenceError::InvalidKey { .. })));
    }

    #[test]
    fn a_binding_goes_by_its_own_title_then_its_actions() {
        struct Named;
        impl Action for Named {
            const ID: &'static str = "test.named";
            const TITLE: &'static str = "The Action";
            const DESCRIPTION: &'static str = "";
            const CATEGORY: &'static str = "";
            type Params = ();
            type Target = PluginTarget<Owner>;
        }
        struct Owner;
        impl Plugin for Owner {
            type Requires = ();
        }

        let mut actions = ActionRegistryBuilder::new();
        actions.register_plugin_action::<Named>().expect("it registers");
        let actions = actions.finish().expect("the registry builds");
        let mut keymaps = KeymapRegistry::new();
        let user = keymaps.push_layer(LayerId::new("user"), 0);
        user.bind::<First>().action::<Named>().keys("a");
        user.bind::<First>().action::<Named>().title("Its Own").keys("b");
        user.bind::<First>().func(|_| Ok(())).keys("c");

        let titles: Vec<&str> = user.bindings().iter().map(|it| it.title_in(&actions)).collect();
        assert_eq!(titles, ["The Action", "Its Own", "Inline Action"]);
    }
}
