use std::cmp::Ordering;
use std::sync::Arc;

use ahash::AHashMap;
use crossterm::event::KeyCode;
use crossterm::event::KeyEvent;
use crossterm::event::KeyEventKind;
use crossterm::event::KeyModifiers;
use snafu::Snafu;

use crate::Tendril;
use crate::action::ActionId;
use crate::action::ActionInvocation;
use crate::action::ActionRegistry;
use crate::action::PluginTarget;
use crate::action::WidgetActionIn;
use crate::context::ExecutionContext;
use crate::event::EventQueue;
use crate::mode::Mode;
use crate::mode::ModeId;
use crate::window::WindowSnapshot;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LayerId(Tendril);

impl LayerId {
    pub fn new(id: impl Into<Tendril>) -> Self {
        Self(id.into())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct KeyChord {
    pub code: KeyCode,
    pub modifiers: KeyModifiers,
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
        Self { code: event.code, modifiers: event.modifiers }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeySequence(pub Vec<KeyChord>);

impl KeySequence {
    pub fn new(chords: impl Into<Vec<KeyChord>>) -> Self {
        Self(chords.into())
    }

    pub fn parse(input: &str) -> Result<Self, ParseKeySequenceError> {
        let mut chords = Vec::new();
        for token in input.split_whitespace() {
            chords.push(parse_key_chord(token)?);
        }
        Ok(Self(chords))
    }
}

impl From<KeyChord> for KeySequence {
    fn from(value: KeyChord) -> Self {
        Self(vec![value])
    }
}

impl From<Vec<KeyChord>> for KeySequence {
    fn from(value: Vec<KeyChord>) -> Self {
        Self(value)
    }
}

impl From<&[KeyChord]> for KeySequence {
    fn from(value: &[KeyChord]) -> Self {
        Self(value.to_vec())
    }
}

impl<const N: usize> From<[KeyChord; N]> for KeySequence {
    fn from(value: [KeyChord; N]) -> Self {
        Self(value.to_vec())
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

fn parse_key_chord(token: &str) -> Result<KeyChord, ParseKeySequenceError> {
    let mut modifiers = KeyModifiers::empty();
    let mut parts = token.split('+').peekable();

    let mut key_part: Option<&str> = None;
    while let Some(part) = parts.next() {
        if parts.peek().is_none() {
            key_part = Some(part);
            break;
        }

        match part.to_ascii_lowercase().as_str() {
            "c" | "ctrl" | "control" => modifiers |= KeyModifiers::CONTROL,
            "a" | "alt" => modifiers |= KeyModifiers::ALT,
            "s" | "shift" => modifiers |= KeyModifiers::SHIFT,
            _ => return Err(ParseKeySequenceError::InvalidChord { token: token.to_string() }),
        }
    }

    let Some(key_part) = key_part else {
        return Err(ParseKeySequenceError::InvalidChord { token: token.to_string() });
    };

    let code = parse_key_code(key_part)?;
    Ok(KeyChord { code, modifiers })
}

// TODO: Review, finalize and add testing for this
fn parse_key_code(token: &str) -> Result<KeyCode, ParseKeySequenceError> {
    let normalized = token.trim();
    let lower = normalized.to_ascii_lowercase();

    let code = match lower.as_str() {
        "enter" | "return" => KeyCode::Enter,
        "esc" | "escape" => KeyCode::Esc,
        "tab" => KeyCode::Tab,
        "backtab" => KeyCode::BackTab,
        "backspace" | "bs" => KeyCode::Backspace,
        "delete" | "del" => KeyCode::Delete,
        "insert" | "ins" => KeyCode::Insert,
        "home" => KeyCode::Home,
        "end" => KeyCode::End,
        "pageup" | "pgup" => KeyCode::PageUp,
        "pagedown" | "pgdown" | "pgdn" => KeyCode::PageDown,
        "left" => KeyCode::Left,
        "right" => KeyCode::Right,
        "up" => KeyCode::Up,
        "down" => KeyCode::Down,
        "space" => KeyCode::Char(' '),
        _ if lower.starts_with('f') && lower.len() > 1 => {
            let n = lower[1..].parse::<u8>().map_err(|_| {
                ParseKeySequenceError::InvalidFunctionKey { token: token.to_string() }
            })?;
            KeyCode::F(n)
        }
        _ => {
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

#[derive(Debug, Clone)]
pub struct Binding {
    pub mode: ModeId,
    pub widget_type: std::any::TypeId,
    pub sequence: KeySequence,
    pub invocation: ActionInvocation,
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
    buffers: &'a mut crate::buffer::BufferMap,
    settings: &'a crate::settings::GlobalSettings,
    snapshot: WindowSnapshot,
    events: &'a mut EventQueue,
    action_queue: &'a mut crate::action::ActionQueue,
    action_registry: &'a ActionRegistry,
    window: &'a mut crate::window::Window,
}

impl<'a> KeybindExecutionContext<'a> {
    pub fn new(
        window: &'a mut crate::window::Window,
        buffers: &'a mut crate::buffer::BufferMap,
        settings: &'a crate::settings::GlobalSettings,
        events: &'a mut EventQueue,
        action_queue: &'a mut crate::action::ActionQueue,
        action_registry: &'a ActionRegistry,
    ) -> Self {
        let snapshot = WindowSnapshot::new(window);
        Self { buffers, settings, snapshot, events, action_queue, action_registry, window }
    }
}

impl ExecutionContext for KeybindExecutionContext<'_> {
    type Ops<'a>
        = crate::window::ImmediateWindowOps<'a>
    where
        Self: 'a;

    fn buffers_mut(&mut self) -> &mut crate::buffer::BufferMap {
        self.buffers
    }

    fn settings(&self) -> &crate::settings::GlobalSettings {
        self.settings
    }

    fn snapshot(&self) -> &WindowSnapshot {
        &self.snapshot
    }

    fn refresh_snapshot(&mut self) {
        self.snapshot = WindowSnapshot::new(self.window);
    }

    fn window_ops(&mut self) -> Self::Ops<'_> {
        self.refresh_snapshot();
        crate::window::ImmediateWindowOps::new(
            self.window,
            self.buffers,
            self.settings,
            self.events,
        )
    }

    fn event_queue(&mut self) -> &mut EventQueue {
        self.events
    }

    fn action_queue(&mut self) -> &mut crate::action::ActionQueue {
        self.action_queue
    }

    fn action_registry(&self) -> &ActionRegistry {
        self.action_registry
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
    Exact { invocation: &'a ActionInvocation },
    ExactAndPrefix { invocation: &'a ActionInvocation },
}

#[derive(Default)]
pub struct KeymapRegistry {
    next_ordinal: u64,
    layers: Vec<KeymapLayer>,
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
                trie.insert(&binding.sequence.0, binding.invocation.clone());
            }
        }
        trie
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
            invocation: ActionInvocation {
                action: ActionId::new(A::ID),
                params,
                dispatch: crate::action::ActionDispatch::Focused, // keybindings always target focus
            },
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
            invocation: ActionInvocation {
                action: ActionId::new(A::ID),
                params,
                dispatch: crate::action::ActionDispatch::Focused, // keybindings always target focus
            },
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
pub struct KeymapTrie {
    root: TrieNode,
}

impl KeymapTrie {
    pub fn insert(&mut self, chords: &[KeyChord], invocation: ActionInvocation) {
        let mut node = &mut self.root;
        for chord in chords {
            node = node.children.entry(chord.clone()).or_default();
        }
        node.invocation = Some(invocation);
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

#[derive(Default)]
struct TrieNode {
    invocation: Option<ActionInvocation>,
    children: AHashMap<KeyChord, TrieNode>,
}
