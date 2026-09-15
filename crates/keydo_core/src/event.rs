use std::any::Any;
use std::any::TypeId;

/// Something that happened, which plugins can listen for.
///
/// Default to [`Global`]: buffer contents, language server results and repository state mean the
/// same thing once every window showing them has closed. [`PerWindow`] is for the events that
/// genuinely are about one window.
pub trait KeydoEvent: Send + Sync + 'static {
    type Payload: Send + Sync + 'static;

    type Scope: Scope;
}

mod sealed {
    pub trait Sealed {}
    impl Sealed for super::Global {}
    impl Sealed for super::PerWindow {}
}

/// Who an event is for: [`Global`] or [`PerWindow`], and nothing else.
///
/// The scope decides both the handle an event can be sent through and the registration it can be
/// listened for with, so the two cannot drift apart. Listening for a per-window event as though it
/// were global does not compile:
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

/// Not about any one window. Delivered once to plugin handlers, against a context with no window
/// in it, and to every window's widgets.
pub struct Global;
impl Scope for Global {}

/// About the window it happened in and meaningless anywhere else: input that window received, or
/// a refresh for a widget it holds. Dropped if that window has closed.
pub struct PerWindow;
impl Scope for PerWindow {}

/// Represents a single, type-erased event instance.
#[derive(Debug)]
pub struct Event {
    pub event_type: TypeId,
    pub event_name: &'static str,
    pub payload: Box<dyn Any + Send + Sync>,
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
        }
    }
}
