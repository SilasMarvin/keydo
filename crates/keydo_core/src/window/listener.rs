use std::any::Any;
use std::any::type_name;
use std::marker::PhantomData;

use snafu::Location;
use snafu::Snafu;
use snafu::location;

use crate::context::CtxMut;
use crate::context::Of;
use crate::context::Taken;
use crate::event::Event;
use crate::tui::widget::Renderable;

#[derive(Debug, Snafu)]
#[snafu(visibility(pub(crate)))]
#[non_exhaustive]
pub enum EventListenerError {
    #[snafu(display("Could not deliver {event_name} to a widget of another type"))]
    #[non_exhaustive]
    WidgetDowncast {
        event_name: &'static str,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("{event_name} carries a payload of another type"))]
    #[non_exhaustive]
    PayloadTypeMismatch {
        event_name: &'static str,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Could not handle {event_name} in a widget"))]
    #[non_exhaustive]
    HandlerFailed {
        event_name: &'static str,
        source: anyhow::Error,
        #[snafu(implicit)]
        location: Location,
    },
}

/// A widget's handler for `E`.
pub(crate) type EventHandler<E, W> = Box<
    dyn Fn(&mut W, &<E as Event>::Payload, &mut CtxMut<'_, Of<W>>) -> anyhow::Result<()>
        + Send
        + Sync,
>;

/// A widget's listener with its types erased.
pub(crate) trait RunnableEventListener: Send + Sync + 'static {
    fn handle_event(
        &self,
        widget: Taken<'_>,
        payload: &(dyn Any + Send + Sync),
    ) -> Result<(), EventListenerError>;
}

pub(crate) struct EventListenerWrapper<E: Event, W: Renderable> {
    pub(crate) _types: PhantomData<fn() -> (E, W)>,
    pub(crate) listener: EventHandler<E, W>,
}

impl<E: Event, W: Renderable> RunnableEventListener for EventListenerWrapper<E, W> {
    fn handle_event(
        &self,
        widget: Taken<'_>,
        payload: &(dyn Any + Send + Sync),
    ) -> Result<(), EventListenerError> {
        let Some(payload) = payload.downcast_ref::<E::Payload>() else {
            return Err(EventListenerError::PayloadTypeMismatch {
                event_name: type_name::<E>(),
                location: location!(),
            });
        };
        match widget.run::<W, _>(|widget, ctx| (self.listener)(widget, payload, ctx)) {
            Some(result) => result.map_err(|source| EventListenerError::HandlerFailed {
                event_name: type_name::<E>(),
                source,
                location: location!(),
            }),
            None => Err(EventListenerError::WidgetDowncast {
                event_name: type_name::<E>(),
                location: location!(),
            }),
        }
    }
}
