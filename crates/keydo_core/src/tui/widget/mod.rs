use std::any::Any;
use std::any::TypeId;
use std::sync::Arc;

use cursor::Cursor;
use ratatui::buffer::Buffer;
use ratatui::layout::Position;
use ratatui::layout::Rect;

use crate::action::ActionRegistry;
use crate::buffer::store::BufferStore;
use crate::config::GlobalConfig;
use crate::context::ExecutionContext;
use crate::context::ExecutionContextInner;
use crate::context::RuntimeEnv;
use crate::keymap::KeymapRegistry;
use crate::live_config::ConfigSnapshot;
use crate::mode::ModeId;
use crate::mode::ModeStack;
use crate::runtime::GlobalRuntime;
use crate::term::TerminalInput;
use crate::tui::widget::document::decoration::GlobalDecorationRegistry;
use crate::tui::widget::document::gutter::GlobalGutterRegistry;
use crate::window::ActiveWidget;
use crate::window::Window;
use crate::window::WindowView;
use crate::workspace::WorkspaceSnapshot;

pub mod cursor;
pub mod document;
pub mod editor;
pub mod input_line;

// TODO: Should this be a Struct wrapper instead of type alias?
pub type WidgetId = u64;

/// An action's verdict after being handed one claimed key: whether to keep
/// claiming the keystream or release it. Returned by a [`KeyClaim`].
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Flow {
    /// Hand me the next key too — the interaction is not finished.
    Continue,
    /// The interaction is done; release the keystream back to the keymap.
    Done,
}

/// A handler that has claimed the keystream: it is handed each subsequent key
/// synchronously (before the next key is interpreted against the keymap) and
/// returns a [`Flow`] verdict.
///
/// Build one with [`widget_claim`] to operate on a concrete widget type.
pub type KeyClaim = Box<
    dyn for<'a> FnMut(
            &mut dyn Focusable,
            WidgetId,
            &mut ExecutionContextInner<'a>,
            crate::keymap::KeyChord,
        ) -> Flow
        + Send,
>;

/// Build a [`KeyClaim`] that operates on the claiming widget as a `W`,
/// mirroring a widget action handler: the closure receives `&mut W` and may
/// mutate it directly. The claim releases with [`Flow::Done`] if the widget is
/// not a `W`.
pub fn widget_claim<W: Focusable>(
    mut f: impl for<'a> FnMut(&mut W, &mut ExecutionContextInner<'a>, crate::keymap::KeyChord) -> Flow
    + Send
    + 'static,
) -> KeyClaim {
    Box::new(move |widget, id, ctx, chord| match widget.as_any_mut().downcast_mut::<W>() {
        Some(w) => f(w, ctx, chord),
        None => {
            tracing::debug!(
                widget_id = id,
                expected = std::any::type_name::<W>(),
                "key claim released: the claiming widget is not the expected type"
            );
            Flow::Done
        }
    })
}

/// The context handed to a widget's `handle_input`. Captures window reads
/// at construction time; writes queue through `&mut Vec<WindowOp>` and are
/// drained by the runtime after the handler returns.

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct WidgetInfo {
    pub id: WidgetId,
    pub widget_type: TypeId,
}

impl WidgetInfo {
    pub fn new(id: WidgetId, widget_type: TypeId) -> Self {
        Self { id, widget_type }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum CurrentWidget {
    RenderOnly(WidgetInfo),
    Focus(ActiveWidget),
}

impl CurrentWidget {
    fn get_mode(&self) -> Option<ModeId> {
        match &self {
            CurrentWidget::RenderOnly(_) => None,
            CurrentWidget::Focus(active_widget) => Some(active_widget.mode),
        }
    }
}

/// Everything a widget may read that is *not* the live window. Paired with a
/// `&Window` to form a per-widget [`ViewContext`].
pub struct ViewEnv<'a> {
    pub env: &'a RuntimeEnv,
    /// What every widget of the frame draws with.
    pub configured: Arc<ConfigSnapshot>,
    pub workspace: &'a WorkspaceSnapshot<'a>,
}

impl<'a> ViewEnv<'a> {
    pub fn new(env: &'a RuntimeEnv, workspace: &'a WorkspaceSnapshot<'a>) -> Self {
        Self { env, configured: env.live_config.load(), workspace }
    }
}

/// The read-only context a widget is laid out and drawn with;
/// [`crate::context::ExecutionContext`] is the write side. The shared [`ViewEnv`] plus the
/// window: all of it for a frame, and all but the widget out of its slot when a handler asks
/// where that widget goes.
pub struct ViewContext<'a> {
    frame: &'a ViewEnv<'a>,
    window: &'a Window,
}

impl<'a> ViewContext<'a> {
    pub fn new(frame: &'a ViewEnv<'a>, window: &'a Window) -> Self {
        Self { frame, window }
    }

    pub fn buffers(&self) -> &Arc<BufferStore> {
        &self.frame.env.buffers
    }

    pub fn config(&self) -> &Arc<GlobalConfig> {
        &self.frame.configured.config
    }

    pub fn runtime(&self) -> &Arc<GlobalRuntime> {
        &self.frame.configured.runtime
    }

    pub fn decorations(&self) -> &GlobalDecorationRegistry {
        &self.frame.env.decorations
    }

    pub fn workspace(&self) -> &WorkspaceSnapshot<'a> {
        self.frame.workspace
    }

    pub fn action_registry(&self) -> &Arc<ActionRegistry> {
        &self.frame.env.actions
    }

    pub fn keymaps(&self) -> &Arc<KeymapRegistry> {
        &self.frame.env.keymaps
    }

    pub fn window(&self) -> WindowView<'_> {
        WindowView::new(self.window)
    }

    /// The seat of a widget drawn in `area`.
    pub fn seat(&self, area: Rect) -> Seat {
        Seat::in_window(self.window, area, &self.frame.configured, self.frame.env)
    }
}

/// Where a widget is drawn, and everything else outside it that decides how it is laid out.
#[derive(Clone)]
pub struct Seat {
    pub area: Rect,
    /// The focused widget's mode.
    pub mode: ModeId,
    pub config: Arc<GlobalConfig>,
    pub gutters: Arc<GlobalGutterRegistry>,
}

impl Seat {
    /// The seat of whatever is drawn in `area` of `window`.
    pub(crate) fn in_window(
        window: &Window,
        area: Rect,
        configured: &ConfigSnapshot,
        env: &RuntimeEnv,
    ) -> Self {
        Self {
            area,
            mode: window.focused_widget().mode,
            config: Arc::clone(&configured.config),
            gutters: Arc::clone(&env.gutters),
        }
    }

    /// This seat moved to `area`.
    pub fn at(&self, area: Rect) -> Self {
        Self { area, ..self.clone() }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DockPosition {
    Top,
    Bottom,
    Left,
    Right,
}

pub struct DockedWidget {
    pub widget: DockedEntry,
    pub position: DockPosition,
    pub size: u16,    // Determines width / height following DockerPosition
    pub priority: u8, // Determines order (e.g., outer bar vs inner bar)
}

impl DockedWidget {
    pub fn new(widget: DockedEntry, position: DockPosition, size: u16, priority: u8) -> Self {
        Self { widget, position, size, priority }
    }
}

/// Where a floating widget can go.
#[derive(Clone, Copy)]
pub struct FloatSpace<'a> {
    /// The whole window.
    pub full: Rect,
    /// Where the main widget is drawn, clear of the docked widgets.
    pub main: Rect,
    /// The cursor drawn beneath the floating widgets.
    pub cursor: FloatCursor<'a>,
    /// Where the floating widgets drawn before this one drew, lowest first.
    pub beneath: &'a [Rect],
    /// The widget this one is attached to, when it is.
    pub host: Option<FloatHost<'a>>,
}

/// The cursor drawn beneath the floating widgets, found the first time a widget asks for it.
#[derive(Clone, Copy)]
pub struct FloatCursor<'a>(CursorSource<'a>);

#[derive(Clone, Copy)]
enum CursorSource<'a> {
    At(Option<Position>),
    Found(&'a dyn Fn() -> Option<Position>),
}

impl<'a> FloatCursor<'a> {
    /// A cursor known to be at `cursor`; `None` for no cursor.
    pub fn at(cursor: Option<Position>) -> FloatCursor<'static> {
        FloatCursor(CursorSource::At(cursor))
    }

    /// A cursor `find` works out when it is asked for.
    pub(crate) fn found(find: &'a dyn Fn() -> Option<Position>) -> Self {
        FloatCursor(CursorSource::Found(find))
    }

    /// Where the cursor is, when one is drawn.
    pub fn get(&self) -> Option<Position> {
        match self.0 {
            CursorSource::At(cursor) => cursor,
            CursorSource::Found(find) => find(),
        }
    }
}

/// The widget a floating widget is attached to.
#[derive(Clone, Copy)]
pub struct FloatHost<'a> {
    pub widget: &'a dyn Focusable,
    /// Where it is drawn, when it is drawn beneath the floating widget.
    pub area: Option<Rect>,
}

impl FloatSpace<'_> {
    /// `full` with nothing docked, no cursor, nothing beneath and no host.
    pub fn bare(full: Rect) -> FloatSpace<'static> {
        FloatSpace { full, main: full, cursor: FloatCursor::at(None), beneath: &[], host: None }
    }
}

/// Where a floating widget goes: the area it renders into, the parts it draws in, and whatever
/// placing it worked out that its `render` needs.
#[derive(Clone)]
pub struct FloatPlacement {
    area: Rect,
    parts: Vec<Rect>,
    kept: Option<Arc<dyn Any + Send + Sync>>,
}

impl std::fmt::Debug for FloatPlacement {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FloatPlacement")
            .field("area", &self.area)
            .field("parts", &self.parts)
            .finish_non_exhaustive()
    }
}

impl FloatPlacement {
    /// All of `area`; hidden when it is empty.
    pub fn whole(area: Rect) -> Self {
        Self::of_parts([area])
    }

    /// Only `parts`, rendering into the area that spans them.
    pub fn of_parts(parts: impl IntoIterator<Item = Rect>) -> Self {
        let parts: Vec<Rect> = parts.into_iter().filter(|part| !part.is_empty()).collect();
        let area = parts.iter().copied().reduce(Rect::union).unwrap_or_default();
        Self { area, parts, kept: None }
    }

    /// Keeps `value` for the widget's `render`, which is handed the placement back in
    /// [`CurrentWidgetContext::kept`].
    pub fn keeping<T: Any + Send + Sync>(mut self, value: T) -> Self {
        self.kept = Some(Arc::new(value));
        self
    }

    /// What [`Self::keeping`] kept, if it was a `T`.
    pub fn kept<T: Any>(&self) -> Option<&T> {
        self.kept.as_deref()?.downcast_ref()
    }

    /// Nowhere: nothing is blanked, drawn or hit.
    pub fn hidden() -> Self {
        Self { area: Rect::default(), parts: Vec::new(), kept: None }
    }

    pub fn area(&self) -> Rect {
        self.area
    }

    pub fn parts(&self) -> &[Rect] {
        &self.parts
    }

    pub fn is_hidden(&self) -> bool {
        self.area.is_empty()
    }
}

pub trait Floatable: Renderable {
    /// Where it goes in `space`; unless hidden, it renders into that area.
    ///
    /// Reads only, so a handler asking where it is and the frame get the same answer. What it
    /// works out for its `render` goes back with the placement: [`FloatPlacement::keeping`].
    fn place(&self, space: FloatSpace<'_>, ctx: &ViewContext) -> FloatPlacement;
}

pub trait FloatableFocusable: Focusable + Floatable {}
impl<T: Focusable + Floatable> FloatableFocusable for T {}

pub struct FloatingWidget {
    pub widget: FloatingEntry,
    pub z_index: u8,
}

pub struct RenderOnlyEntry {
    pub widget: Box<dyn Renderable>,
    pub widget_type: TypeId,
}

impl RenderOnlyEntry {
    pub fn new(widget: Box<dyn Renderable>) -> Self {
        let widget_type = widget.as_any().type_id();
        Self { widget, widget_type }
    }
}

pub struct FocusEntry {
    pub widget: Box<dyn Focusable>,
    pub widget_type: TypeId,
    pub(crate) modes: ModeStack,
}

impl FocusEntry {
    pub fn new(widget: Box<dyn Focusable>, mode: ModeId) -> Self {
        let widget_type = widget.as_any().type_id();
        Self { widget, widget_type, modes: ModeStack::new(mode) }
    }

    pub fn as_any(&self) -> &dyn Any {
        self.widget.as_any()
    }

    pub fn as_any_mut(&mut self) -> &mut dyn Any {
        self.widget.as_any_mut()
    }

    /// The widget as `&dyn Renderable` (focus widgets are renderable too).
    pub fn as_renderable(&self) -> &dyn Renderable {
        &*self.widget
    }

    /// The widget as `&dyn Focusable`.
    pub fn as_focusable(&self) -> &dyn Focusable {
        &*self.widget
    }
}

pub enum FocusEntryRef<'a> {
    Standard(&'a FocusEntry),
    Floating(&'a FloatingFocusEntry),
}

impl<'a> FocusEntryRef<'a> {
    pub fn widget_type(&self) -> TypeId {
        match self {
            FocusEntryRef::Standard(entry) => entry.widget_type,
            FocusEntryRef::Floating(entry) => entry.widget_type,
        }
    }

    pub fn modes(&self) -> &ModeStack {
        match self {
            FocusEntryRef::Standard(entry) => &entry.modes,
            FocusEntryRef::Floating(entry) => &entry.modes,
        }
    }

    pub fn widget(&self) -> &'a dyn Focusable {
        match *self {
            FocusEntryRef::Standard(entry) => &*entry.widget,
            FocusEntryRef::Floating(entry) => &*entry.widget,
        }
    }
}

pub enum FocusEntryMut<'a> {
    Standard(&'a mut FocusEntry),
    Floating(&'a mut FloatingFocusEntry),
}

impl FocusEntryMut<'_> {
    pub fn widget_type(&self) -> TypeId {
        match self {
            FocusEntryMut::Standard(entry) => entry.widget_type,
            FocusEntryMut::Floating(entry) => entry.widget_type,
        }
    }

    pub(crate) fn modes_mut(&mut self) -> &mut ModeStack {
        match self {
            FocusEntryMut::Standard(entry) => &mut entry.modes,
            FocusEntryMut::Floating(entry) => &mut entry.modes,
        }
    }

    pub fn widget_mut(&mut self) -> &mut dyn Focusable {
        match self {
            FocusEntryMut::Standard(entry) => &mut *entry.widget,
            FocusEntryMut::Floating(entry) => &mut *entry.widget,
        }
    }
}

pub enum DockedEntry {
    RenderOnly(RenderOnlyEntry),
    Focus(FocusEntry),
}

pub enum FloatingEntry {
    RenderOnly(FloatingRenderOnlyEntry),
    Focus(FloatingFocusEntry),
}

impl From<RenderOnlyEntry> for DockedEntry {
    fn from(entry: RenderOnlyEntry) -> Self {
        DockedEntry::RenderOnly(entry)
    }
}

impl From<FocusEntry> for DockedEntry {
    fn from(entry: FocusEntry) -> Self {
        DockedEntry::Focus(entry)
    }
}

impl From<FloatingRenderOnlyEntry> for FloatingEntry {
    fn from(entry: FloatingRenderOnlyEntry) -> Self {
        FloatingEntry::RenderOnly(entry)
    }
}

impl From<FloatingFocusEntry> for FloatingEntry {
    fn from(entry: FloatingFocusEntry) -> Self {
        FloatingEntry::Focus(entry)
    }
}

pub struct FloatingRenderOnlyEntry {
    pub widget: Box<dyn Floatable>,
    pub widget_type: TypeId,
}

impl FloatingRenderOnlyEntry {
    pub fn new(widget: Box<dyn Floatable>) -> Self {
        let widget_type = widget.as_any().type_id();
        Self { widget, widget_type }
    }
}

pub struct FloatingFocusEntry {
    pub widget: Box<dyn FloatableFocusable>,
    pub widget_type: TypeId,
    pub(crate) modes: ModeStack,
}

impl FloatingFocusEntry {
    pub fn new(widget: Box<dyn FloatableFocusable>, mode: ModeId) -> Self {
        let widget_type = widget.as_any().type_id();
        Self { widget, widget_type, modes: ModeStack::new(mode) }
    }
}

impl DockedEntry {
    pub fn widget_type_id(&self) -> TypeId {
        match self {
            DockedEntry::RenderOnly(entry) => entry.widget_type,
            DockedEntry::Focus(entry) => entry.widget_type,
        }
    }

    pub fn as_any(&self) -> &dyn Any {
        match self {
            DockedEntry::RenderOnly(entry) => entry.widget.as_any(),
            DockedEntry::Focus(entry) => entry.widget.as_any(),
        }
    }

    pub fn as_any_mut(&mut self) -> &mut dyn Any {
        match self {
            DockedEntry::RenderOnly(entry) => entry.widget.as_any_mut(),
            DockedEntry::Focus(entry) => entry.widget.as_any_mut(),
        }
    }

    pub fn as_render_mut(&mut self) -> Option<&mut dyn Renderable> {
        match self {
            DockedEntry::RenderOnly(entry) => Some(&mut *entry.widget),
            DockedEntry::Focus(_) => None,
        }
    }

    /// The widget as `&mut dyn Renderable`, regardless of variant (focus widgets
    /// are `Renderable` too, via trait upcast).
    pub fn as_renderable_mut(&mut self) -> &mut dyn Renderable {
        match self {
            DockedEntry::RenderOnly(entry) => &mut *entry.widget,
            DockedEntry::Focus(entry) => &mut *entry.widget,
        }
    }

    /// The widget as `&dyn Renderable`, regardless of variant.
    pub fn as_renderable(&self) -> &dyn Renderable {
        match self {
            DockedEntry::RenderOnly(entry) => &*entry.widget,
            DockedEntry::Focus(entry) => &*entry.widget,
        }
    }

    /// The widget as `&dyn Focusable`, or `None` for a render-only widget.
    pub fn as_focusable(&self) -> Option<&dyn Focusable> {
        match self {
            DockedEntry::Focus(entry) => Some(&*entry.widget),
            DockedEntry::RenderOnly(_) => None,
        }
    }

    pub fn as_focus_mut(&mut self) -> Option<FocusEntryMut<'_>> {
        match self {
            DockedEntry::Focus(entry) => Some(FocusEntryMut::Standard(entry)),
            DockedEntry::RenderOnly(_) => None,
        }
    }

    pub fn as_focus(&self) -> Option<FocusEntryRef<'_>> {
        match self {
            DockedEntry::Focus(entry) => Some(FocusEntryRef::Standard(entry)),
            DockedEntry::RenderOnly(_) => None,
        }
    }
}

impl FloatingEntry {
    pub fn widget_type_id(&self) -> TypeId {
        match self {
            FloatingEntry::RenderOnly(entry) => entry.widget_type,
            FloatingEntry::Focus(entry) => entry.widget_type,
        }
    }

    pub fn as_any(&self) -> &dyn Any {
        match self {
            FloatingEntry::RenderOnly(entry) => entry.widget.as_any(),
            FloatingEntry::Focus(entry) => entry.widget.as_any(),
        }
    }

    pub fn as_any_mut(&mut self) -> &mut dyn Any {
        match self {
            FloatingEntry::RenderOnly(entry) => entry.widget.as_any_mut(),
            FloatingEntry::Focus(entry) => entry.widget.as_any_mut(),
        }
    }

    pub fn as_render_mut(&mut self) -> Option<&mut dyn Renderable> {
        match self {
            FloatingEntry::RenderOnly(entry) => Some(&mut *entry.widget),
            FloatingEntry::Focus(_) => None,
        }
    }

    /// The widget as `&mut dyn Renderable`, regardless of variant.
    pub fn as_renderable_mut(&mut self) -> &mut dyn Renderable {
        match self {
            FloatingEntry::RenderOnly(entry) => &mut *entry.widget,
            FloatingEntry::Focus(entry) => &mut *entry.widget,
        }
    }

    /// The widget as `&dyn Renderable`, regardless of variant.
    pub fn as_renderable(&self) -> &dyn Renderable {
        match self {
            FloatingEntry::RenderOnly(entry) => &*entry.widget,
            FloatingEntry::Focus(entry) => &*entry.widget,
        }
    }

    /// The widget as `&dyn Focusable`, or `None` for a render-only widget.
    pub fn as_focusable(&self) -> Option<&dyn Focusable> {
        match self {
            FloatingEntry::Focus(entry) => Some(&*entry.widget),
            FloatingEntry::RenderOnly(_) => None,
        }
    }

    pub fn as_focus_mut(&mut self) -> Option<FocusEntryMut<'_>> {
        match self {
            FloatingEntry::Focus(entry) => Some(FocusEntryMut::Floating(entry)),
            FloatingEntry::RenderOnly(_) => None,
        }
    }

    pub fn as_focus(&self) -> Option<FocusEntryRef<'_>> {
        match self {
            FloatingEntry::Focus(entry) => Some(FocusEntryRef::Floating(entry)),
            FloatingEntry::RenderOnly(_) => None,
        }
    }

    pub(crate) fn place(&self, space: FloatSpace<'_>, ctx: &ViewContext) -> FloatPlacement {
        match self {
            FloatingEntry::RenderOnly(entry) => entry.widget.place(space, ctx),
            FloatingEntry::Focus(entry) => entry.widget.place(space, ctx),
        }
    }
}

#[derive(Clone, Debug)]
pub struct CurrentWidgetContext {
    pub widget: CurrentWidget,
    /// How a floating widget placed itself, in its `render` and its `settle`.
    pub placement: Option<FloatPlacement>,
}

impl CurrentWidgetContext {
    pub fn new(widget: CurrentWidget) -> Self {
        Self { widget, placement: None }
    }

    /// What this floating widget's placement kept, if that was a `T`.
    pub fn kept<T: Any>(&self) -> Option<&T> {
        self.placement.as_ref()?.kept()
    }
}

pub trait Renderable: Any + Send + Sync + 'static {
    /// Draws the widget into `area` as it stands. Reads only: what a frame shows is settled
    /// before it is drawn, in [`Self::settle`].
    fn render(
        &self,
        area: Rect,
        buf: &mut Buffer,
        view_context: &ViewContext,
        current_widget_context: CurrentWidgetContext,
    );

    /// Bring derived state back into agreement with its sources; gets no payload.
    ///
    /// The one place state that depends on where the widget is drawn is saved, against the
    /// [`Seat`] `ctx` gives it.
    ///
    /// May act through `ctx`, but repeated settles with nothing changed in between must
    /// queue nothing: the window is settled again after its writes apply. The settling
    /// widget is detached, so reads of its own slot through `ctx` answer `None`. Runs after
    /// every handler; gate anything expensive.
    fn settle(
        &mut self,
        _ctx: &mut dyn ExecutionContext,
        _current_widget_context: CurrentWidgetContext,
    ) {
    }

    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
}

pub trait Focusable: Renderable {
    fn on_focus(&mut self) {}

    fn on_blur(&mut self) {}

    fn cursor(&self, _area: Rect, _ctx: &ViewContext) -> Option<Cursor> {
        None
    }

    /// Receives input no binding took: keys and pastes while focused, mouse events over this
    /// widget.
    fn handle_input(&mut self, _input: &TerminalInput, _ctx: &mut dyn ExecutionContext) {}
}
