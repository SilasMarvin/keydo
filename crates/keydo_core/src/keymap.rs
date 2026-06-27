use std::any::TypeId;
use std::cmp::Ordering;
use std::num::NonZeroUsize;
use std::sync::Arc;

use ahash::AHashMap;
use crossterm::event::KeyCode;
use crossterm::event::KeyEvent;
use crossterm::event::KeyEventKind;
use crossterm::event::KeyModifiers;
use snafu::Snafu;
use tracing::warn;

use crate::Tendril;
use crate::action::ActionId;
use crate::action::ActionInvocation;
use crate::action::ActionRegistry;
use crate::action::PluginTarget;
use crate::action::WidgetActionIn;
use crate::context::ExecutionContext;
use crate::dispatch::DispatchBus;
use crate::mode::Mode;
use crate::mode::ModeId;
use crate::server::ServerSnapshot;
use crate::tui::widget::Renderable;
use crate::window::WindowSnapshot;
use crate::workspace::WorkspaceSnapshot;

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

/// The inverse of [`parse_key_chord`]: `Ctrl+Alt+x`, `PageUp`, `g`.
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
            code => write!(f, "{code:?}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum KeySequenceToken {
    Chord(KeyChord),
    Leader,
}

impl KeyChord {
    pub fn from_key_event(event: KeyEvent) -> Option<Self> {
        match event.kind {
            KeyEventKind::Press | KeyEventKind::Repeat => Some(Self::from(event)),
            KeyEventKind::Release => None,
        }
    }
}

impl From<KeyEvent> for KeyChord {
    fn from(event: KeyEvent) -> Self {
        // Terminals report shifted characters both pre-shifted (e.g. 'W') and
        // with the SHIFT modifier set. The char already encodes the shift, so
        // drop the modifier to match parsed bindings ("W" parses with no
        // modifiers; `parse_key_chord` rejects Shift+<char> outright).
        let modifiers = match event.code {
            KeyCode::Char(_) => event.modifiers - KeyModifiers::SHIFT,
            _ => event.modifiers,
        };
        Self { code: event.code, modifiers }
    }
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
pub enum ParseKeySequenceError {
    #[snafu(display("Invalid key chord: {token}"))]
    InvalidChord { token: String },

    #[snafu(display("Invalid key: {token}"))]
    InvalidKey { token: String },

    #[snafu(display("Invalid function key: {token}"))]
    InvalidFunctionKey { token: String },
}

// Some control-key chords are collapsed by terminals into non-modified key codes, which makes
// them effectively unbindable (or indistinguishable from another key). Keep this list small and
// warn early so users are not surprised when a binding never fires.
//
// TODO: TBH this is from perplexity, need to review this more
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
            if let Some(rest) = normalized.strip_prefix('F') {
                if !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()) {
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
        other => format!("{other:?}"),
    }
}
#[derive(Debug, Clone)]
pub struct Binding {
    pub mode: ModeId,
    pub widget_type: std::any::TypeId,
    pub sequence: KeySequence,
    pub invocation: BindingInvocation,
}

#[derive(Clone)]
pub enum ParamsSource {
    Unit,
    Static(Arc<dyn std::any::Any + Send + Sync>),
    Dynamic(
        Arc<
            dyn for<'a> Fn(&mut KeybindExecutionContext<'a>) -> Arc<dyn std::any::Any + Send + Sync>
                + Send
                + Sync,
        >,
    ),
}

impl ParamsSource {
    pub fn static_value<T: Send + Sync + 'static>(value: T) -> Self {
        Self::Static(Arc::new(value))
    }
}

/// A snapshot of the pending-key machine at the moment it was taken — a
/// plain copy, not a live view, so it can lag the machine by design. On a
/// keybind's execution context the snapshot is from the instant the
/// binding fired
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PendingKeysSnapshot {
    /// The chord sequence that resolved (for a fired keybind: the keys
    /// that matched it).
    pub keys: Vec<KeyChord>,
    /// The count prefix typed before the sequence (`3w`).
    pub count: Option<NonZeroUsize>,
}

impl PendingKeysSnapshot {
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty() && self.count.is_none()
    }
}

/// vim's `showcmd` shape: the count then the chords, `3g`.
impl std::fmt::Display for PendingKeysSnapshot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(count) = self.count {
            write!(f, "{count}")?;
        }
        for key in &self.keys {
            write!(f, "{key}")?;
        }
        Ok(())
    }
}

#[derive(Clone)]
pub enum BindingInvocation {
    Action(ActionInvocation),
    Inline(
        Arc<dyn for<'a> Fn(&mut KeybindExecutionContext<'a>) -> anyhow::Result<()> + Send + Sync>,
    ),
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
            Self::Dynamic(_) => f.write_str("ParamsSource::Dynamic(..)"),
        }
    }
}

impl ParamsSource {
    pub fn evaluate<'a>(
        &self,
        ctx: &mut KeybindExecutionContext<'a>,
    ) -> Arc<dyn std::any::Any + Send + Sync> {
        match self {
            Self::Unit => Arc::new(()),
            Self::Static(payload) => Arc::clone(payload),
            Self::Dynamic(f) => f(ctx),
        }
    }
}

pub struct KeybindExecutionContext<'a> {
    buffers: Arc<crate::buffer::store::BufferStore>,
    config: Arc<crate::config::GlobalConfig>,
    runtime: Arc<crate::runtime::GlobalRuntime>,
    snapshot: WindowSnapshot,
    dispatch: DispatchBus,
    action_registry: &'a ActionRegistry,
    window: &'a mut crate::window::Window,
    server_snapshot: ServerSnapshot,
    workspace_snapshot: WorkspaceSnapshot<'a>,
    keymaps: Arc<KeymapRegistry>,
}

impl<'a> KeybindExecutionContext<'a> {
    pub fn new(
        window: &'a mut crate::window::Window,
        buffers: Arc<crate::buffer::store::BufferStore>,
        config: Arc<crate::config::GlobalConfig>,
        runtime: Arc<crate::runtime::GlobalRuntime>,
        dispatch: DispatchBus,
        action_registry: &'a ActionRegistry,
        server_snapshot: ServerSnapshot,
        keymaps: Arc<KeymapRegistry>,
        snapshot: WindowSnapshot,
        workspace_snapshot: WorkspaceSnapshot<'a>,
    ) -> Self {
        Self {
            buffers,
            config,
            runtime,
            snapshot,
            dispatch,
            action_registry,
            window,
            server_snapshot,
            workspace_snapshot,
            keymaps,
        }
    }
}

impl ExecutionContext for KeybindExecutionContext<'_> {
    type Ops<'a>
        = crate::window::ImmediateWindowOps<'a>
    where
        Self: 'a;

    fn buffers(&self) -> &Arc<crate::buffer::store::BufferStore> {
        &self.buffers
    }

    fn config(&self) -> &Arc<crate::config::GlobalConfig> {
        &self.config
    }

    fn runtime(&self) -> &Arc<crate::runtime::GlobalRuntime> {
        &self.runtime
    }

    fn keymaps(&self) -> &Arc<KeymapRegistry> {
        &self.keymaps
    }

    fn server(&self) -> &ServerSnapshot {
        &self.server_snapshot
    }

    fn workspace(&self) -> &WorkspaceSnapshot<'_> {
        &self.workspace_snapshot
    }

    fn refresh_snapshot(&mut self) {
        // The pending-key context survives the refresh: it describes what
        // fired this execution, not the window's current state.
        let pending_keys = std::mem::take(&mut self.snapshot.pending_keys);
        self.snapshot = WindowSnapshot::new(self.window, pending_keys);
    }

    fn window(&mut self) -> Self::Ops<'_> {
        self.refresh_snapshot();
        crate::window::ImmediateWindowOps::new(
            self.window,
            self.buffers.clone(),
            self.config.as_ref(),
            self.dispatch.clone(),
            self.snapshot.pending_keys.clone(),
        )
    }

    fn dispatch(&self) -> &DispatchBus {
        &self.dispatch
    }

    fn action_registry(&self) -> &ActionRegistry {
        self.action_registry
    }

    fn snapshot(&self) -> &WindowSnapshot {
        &self.snapshot
    }
}

#[derive(Debug, Clone)]
pub struct KeymapLayer {
    pub id: LayerId,
    pub priority: i32,
    pub(crate) ordinal: u64,
    pub bindings: Vec<Binding>,
}

#[derive(Debug, Clone, Copy)]
pub enum KeymapMatch<'a> {
    NoMatch,
    Prefix,
    Exact { invocation: &'a BindingInvocation },
    ExactAndPrefix { invocation: &'a BindingInvocation },
}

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
        self.layers.push(KeymapLayer { id, priority, ordinal, bindings: Vec::new() });
        self.layers.last_mut().expect("just pushed")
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
        self.build_trie_for_mode(TypeId::of::<T>(), mode)
    }

    pub fn build_trie_for_mode(&self, widget_type: std::any::TypeId, mode: &ModeId) -> KeymapTrie {
        let mut layers: Vec<&KeymapLayer> = self
            .layers
            .iter()
            .filter(|layer| {
                layer.bindings.iter().any(|b| &b.mode == mode && b.widget_type == widget_type)
            })
            .collect();
        layers.sort_by(|a, b| binding_precedence_cmp(a, b));

        let mut trie = KeymapTrie::default();
        for layer in layers {
            for binding in &layer.bindings {
                if &binding.mode != mode || binding.widget_type != widget_type {
                    continue;
                }
                let sequence = binding.sequence.expand_with_leader(&self.leader);
                trie.insert(&sequence, binding.invocation.clone());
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

pub struct KeyBindingBuilder<'a, M: Mode> {
    layer: &'a mut KeymapLayer,
    _marker: std::marker::PhantomData<M>,
}

impl<'a, M: Mode> KeyBindingBuilder<'a, M> {
    pub fn action<A>(self) -> KeyBindingActionBuilder<'a, M, A>
    where
        A::Target: PushBinding<M, A>,
        A: crate::action::KeydoAction<Params = ()>,
    {
        KeyBindingActionBuilder { layer: self.layer, _marker: std::marker::PhantomData }
    }

    pub fn action_with_payload<A, P>(
        self,
        payload: P,
    ) -> KeyBindingActionBuilderWithPayload<'a, M, A>
    where
        M: Mode,
        A: crate::action::KeydoAction,
        A::Params: Send + Sync + 'static,
        A::Target: PushBindingWithPayload<M, A>,
        P: Into<A::Params>,
    {
        KeyBindingActionBuilderWithPayload {
            layer: self.layer,
            payload: ParamsSource::Static(Arc::new(payload.into())),
            _marker: std::marker::PhantomData,
        }
    }

    pub fn action_with_dynamic_payload<A, F, P>(
        self,
        f: F,
    ) -> KeyBindingActionBuilderWithPayload<'a, M, A>
    where
        M: Mode,
        A: crate::action::KeydoAction,
        A::Params: Send + Sync + 'static,
        A::Target: PushBindingWithPayload<M, A>,
        F: for<'ctx> Fn(&mut KeybindExecutionContext<'ctx>) -> P + Send + Sync + 'static,
        P: Into<A::Params>,
    {
        let payload = ParamsSource::Dynamic(Arc::new(move |ctx| {
            Arc::new(f(ctx).into()) as Arc<dyn std::any::Any + Send + Sync>
        }));

        KeyBindingActionBuilderWithPayload {
            layer: self.layer,
            payload,
            _marker: std::marker::PhantomData,
        }
    }

    pub fn func<F>(self, f: F) -> KeyBindingFnBuilder<'a, M>
    where
        F: for<'ctx> Fn(&mut KeybindExecutionContext<'ctx>) -> anyhow::Result<()>
            + Send
            + Sync
            + 'static,
    {
        KeyBindingFnBuilder {
            layer: self.layer,
            handler: Arc::new(f),
            _marker: std::marker::PhantomData,
        }
    }
}

pub struct KeyBindingActionBuilder<'a, M: Mode, A: crate::action::KeydoAction<Params = ()>> {
    layer: &'a mut KeymapLayer,
    _marker: std::marker::PhantomData<(M, A)>,
}

impl<'a, M, A> KeyBindingActionBuilder<'a, M, A>
where
    M: Mode,
    A::Target: PushBinding<M, A>,
    A: crate::action::KeydoAction<Params = ()>,
{
    pub fn keys(self, sequence: impl Into<KeySequence>) -> &'a mut KeymapLayer {
        <A::Target as PushBinding<M, A>>::push(self.layer, sequence.into());
        self.layer
    }
}

pub struct KeyBindingActionBuilderWithPayload<'a, M: Mode, A: crate::action::KeydoAction> {
    layer: &'a mut KeymapLayer,
    payload: ParamsSource,
    _marker: std::marker::PhantomData<(M, A)>,
}

pub struct KeyBindingFnBuilder<'a, M: Mode> {
    layer: &'a mut KeymapLayer,
    handler: Arc<
        dyn for<'ctx> Fn(&mut KeybindExecutionContext<'ctx>) -> anyhow::Result<()> + Send + Sync,
    >,
    _marker: std::marker::PhantomData<M>,
}

impl<'a, M: Mode> KeyBindingFnBuilder<'a, M> {
    pub fn keys(self, sequence: impl Into<KeySequence>) -> &'a mut KeymapLayer {
        self.layer.bindings.push(Binding {
            mode: ModeId::new(M::ID),
            widget_type: std::any::TypeId::of::<M::Widget>(),
            sequence: sequence.into(),
            invocation: BindingInvocation::Inline(self.handler),
        });
        self.layer
    }
}

impl<'a, M, A> KeyBindingActionBuilderWithPayload<'a, M, A>
where
    M: Mode,
    A: crate::action::KeydoAction,
    A::Params: Send + Sync + 'static,
    A::Target: PushBindingWithPayload<M, A>,
{
    pub fn keys(self, sequence: impl Into<KeySequence>) -> &'a mut KeymapLayer {
        <A::Target as PushBindingWithPayload<M, A>>::push(
            self.layer,
            sequence.into(),
            self.payload,
        );
        self.layer
    }
}

pub trait PushBinding<M: Mode, A: crate::action::KeydoAction<Params = ()>> {
    fn push(layer: &mut KeymapLayer, sequence: KeySequence);
}

pub trait PushBindingWithPayload<M: Mode, A: crate::action::KeydoAction> {
    fn push(layer: &mut KeymapLayer, sequence: KeySequence, params: ParamsSource);
}

impl<M, A, P> PushBinding<M, A> for PluginTarget<P>
where
    M: Mode,
    P: crate::plugin::Plugin,
    A: crate::action::KeydoAction<Params = (), Target = PluginTarget<P>>,
{
    fn push(layer: &mut KeymapLayer, sequence: KeySequence) {
        <Self as PushBindingWithPayload<M, A>>::push(layer, sequence, ParamsSource::Unit);
    }
}

impl<M, A, P> PushBindingWithPayload<M, A> for PluginTarget<P>
where
    M: Mode,
    P: crate::plugin::Plugin,
    A: crate::action::KeydoAction<Target = PluginTarget<P>>,
{
    fn push(layer: &mut KeymapLayer, sequence: KeySequence, params: ParamsSource) {
        layer.bindings.push(Binding {
            mode: ModeId::new(M::ID),
            widget_type: std::any::TypeId::of::<M::Widget>(),
            sequence,
            invocation: BindingInvocation::Action(ActionInvocation {
                action: ActionId::new(A::ID),
                params,
                dispatch: Some(crate::action::WidgetDispatch::Focused), /* keybindings always
                                                                         * target focus */
            }),
        });
    }
}

impl<M, A> PushBinding<M, A> for crate::action::WidgetTarget<M::Widget>
where
    M: Mode,
    A: crate::action::KeydoAction<Params = (), Target = crate::action::WidgetTarget<M::Widget>>
        + WidgetActionIn<M>,
{
    fn push(layer: &mut KeymapLayer, sequence: KeySequence) {
        <Self as PushBindingWithPayload<M, A>>::push(layer, sequence, ParamsSource::Unit);
    }
}

impl<M, A> PushBindingWithPayload<M, A> for crate::action::WidgetTarget<M::Widget>
where
    M: Mode,
    A: crate::action::KeydoAction<Target = crate::action::WidgetTarget<M::Widget>>
        + WidgetActionIn<M>,
{
    fn push(layer: &mut KeymapLayer, sequence: KeySequence, params: ParamsSource) {
        layer.bindings.push(Binding {
            mode: ModeId::new(M::ID),
            widget_type: std::any::TypeId::of::<M::Widget>(),
            sequence,
            invocation: BindingInvocation::Action(ActionInvocation {
                action: ActionId::new(A::ID),
                params,
                dispatch: Some(crate::action::WidgetDispatch::Focused), /* keybindings always
                                                                         * target focus */
            }),
        });
    }
}

impl KeymapLayer {
    pub fn bind<M: Mode>(&mut self) -> KeyBindingBuilder<'_, M> {
        KeyBindingBuilder { layer: self, _marker: std::marker::PhantomData }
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
    invocation: Option<BindingInvocation>,
    children: AHashMap<KeyChord, TrieNode>,
}

#[derive(Default)]
pub struct KeymapTrie {
    root: TrieNode,
}

impl KeymapTrie {
    pub fn insert(&mut self, chords: &[KeyChord], invocation: BindingInvocation) {
        let mut node = &mut self.root;
        for chord in chords {
            node = node.children.entry(chord.clone()).or_default();
        }
        node.invocation = Some(invocation);
    }

    pub fn flatten(&self) -> Vec<(Vec<KeyChord>, BindingInvocation)> {
        let mut flat = vec![];
        let mut stack: Vec<(Vec<KeyChord>, &TrieNode)> = vec![(vec![], &self.root)];

        while let Some((prefix, item)) = stack.pop() {
            if let Some(binding_invocation) = &item.invocation {
                flat.push((prefix.clone(), binding_invocation.clone()));
            }
            for (chord, node) in &item.children {
                stack.push((prefix.clone().into_iter().chain([chord.clone()]).collect(), node));
            }
        }

        flat
    }

    pub fn r#match<'a>(&'a self, prefix: &[KeyChord]) -> KeymapMatch<'a> {
        let mut node = &self.root;
        for chord in prefix {
            let Some(next) = node.children.get(chord) else {
                return KeymapMatch::NoMatch;
            };
            node = next;
        }

        let has_children = !node.children.is_empty();
        match node.invocation.as_ref() {
            None if has_children => KeymapMatch::Prefix,
            None => KeymapMatch::NoMatch,
            Some(invocation) if has_children => KeymapMatch::ExactAndPrefix { invocation },
            Some(invocation) => KeymapMatch::Exact { invocation },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn pending_keys_snapshot_displays_count_then_keys() {
        let snapshot = PendingKeysSnapshot {
            keys: vec![parse_key_chord("g").unwrap()],
            count: std::num::NonZeroUsize::new(3),
        };
        assert_eq!(snapshot.to_string(), "3g");
        assert!(!snapshot.is_empty());
        assert!(PendingKeysSnapshot::default().is_empty());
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
}
