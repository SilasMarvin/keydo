use std::any::Any;
use std::any::TypeId;

/// Something that happened, which plugins can listen for.
///
/// An event is not about a window unless it says so. Buffer contents, language server results,
/// repository state: a window is a view onto those, not the owner of them, and an event about
/// them keeps meaning the same thing when every window showing it has closed.
///
/// The ones that genuinely are about a window say so with [`WindowEvent`].
pub trait KeydoEvent: Send + Sync + 'static {
    type Payload: Send + Sync + 'static;

    /// Who this is for. The handle it can be sent through and the registration it can be
    /// listened for with both follow from this, so the two cannot disagree: a
    /// [`PerWindow`] event sent on a window-independent bus, or listened for with `on`
    /// rather than `on_window`, does not compile.
    type Scope: Scope;

    /// Whether this counts as the editor being busy.
    ///
    /// Almost everything does. A self-scheduled tick — an animation frame, a poll — does not:
    /// it is the editor talking to itself, and counting it as activity means the editor is
    /// never quiet, so nothing waiting on a quiet moment ever runs. A spinner at 110ms against
    /// a 250ms idle is enough to starve it forever.
    const BUSY: bool = true;
}

mod sealed {
    pub trait Sealed {}
    impl Sealed for super::Global {}
    impl Sealed for super::PerWindow {}
}

/// Who an event is for. One of [`Global`] or [`PerWindow`], and nothing else.
///
/// The scope decides both how an event is sent and how it is listened for, so the two cannot
/// drift apart. Listening for a per-window event as though it were global does not compile:
///
/// ```compile_fail
/// use keydo_core::event::Global;
/// use keydo_core::event::KeydoEvent;
/// use keydo_core::window::WindowOpened;
///
/// fn listen_globally<E: KeydoEvent<Scope = Global>>() {}
/// listen_globally::<WindowOpened>();
/// ```
///
/// Nor does sending a global one as though it belonged to a window:
///
/// ```compile_fail
/// use keydo_core::buffer::events::SavedBuffer;
/// use keydo_core::event::KeydoEvent;
/// use keydo_core::event::PerWindow;
///
/// fn send_to_one_window<E: KeydoEvent<Scope = PerWindow>>() {}
/// send_to_one_window::<SavedBuffer>();
/// ```
pub trait Scope: sealed::Sealed + Send + Sync + 'static {}

/// Not about any one window. Delivered once to plugin handlers, against a context with no
/// window in it, and to every window's widgets.
pub struct Global;
impl Scope for Global {}

/// About the window it happened in, and meaningless anywhere else: input that window received,
/// or a refresh for a widget it holds. Delivered to that window or not at all — if it has
/// closed, so has the widget the event was for.
pub struct PerWindow;
impl Scope for PerWindow {}

/// Represents a single, type-erased event instance.
#[derive(Debug)]
pub struct Event {
    pub event_type: TypeId,
    pub event_name: &'static str,
    pub payload: Box<dyn Any + Send + Sync>,
    /// [`KeydoEvent::BUSY`], carried here because the runner only sees a type-erased event.
    pub busy: bool,
}

impl Event {
    pub fn new<E: KeydoEvent>(payload: E::Payload) -> Self
    where
        E::Payload: Send + Sync + 'static,
    {
        Self {
            event_type: TypeId::of::<E>(),
            event_name: std::any::type_name::<E>(),
            payload: Box::new(payload),
            busy: E::BUSY,
        }
    }
}
