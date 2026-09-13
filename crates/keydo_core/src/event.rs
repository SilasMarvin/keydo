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

    /// Whether this counts as the editor being busy.
    ///
    /// Almost everything does. A self-scheduled tick — an animation frame, a poll — does not:
    /// it is the editor talking to itself, and counting it as activity means the editor is
    /// never quiet, so nothing waiting on a quiet moment ever runs. A spinner at 110ms against
    /// a 250ms idle is enough to starve it forever.
    const BUSY: bool = true;
}

/// An event that means nothing outside the window it happened in.
///
/// Input the window received, or a refresh for a widget it holds. These are delivered to that
/// window or not at all — if it has closed, so has the widget the event was for.
///
/// Implementing this changes how the event is dispatched and registered: it needs a
/// `WindowDispatch` to send and `registrar.on_window` to listen for, and its handlers get a
/// context that has a window in it.
pub trait WindowEvent: KeydoEvent {}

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
