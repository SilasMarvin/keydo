use std::any::Any;
use std::any::TypeId;
use std::marker::PhantomData;

use snafu::Location;
use snafu::Snafu;
use snafu::location;

use crate::context::CtxMut;
use crate::context::Of;
use crate::context::Taken;
use crate::event::KeydoEvent;
use crate::plugin::PluginResult;
use crate::tui::widget::Renderable;

pub struct EventHandlerWithContext;
pub struct EventHandlerWithoutContext;

#[derive(Debug, Snafu)]
#[snafu(visibility(pub))]
pub enum EventListenerError {
    #[snafu(display("Widget type mismatch for event {event_type:?}"))]
    WidgetDowncast {
        event_type: TypeId,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Payload type mismatch for event {event_type:?}"))]
    PayloadTypeMismatch {
        event_type: TypeId,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Widget event handler failed for event {event_type:?}"))]
    HandlerFailed {
        event_type: TypeId,
        source: anyhow::Error,
        #[snafu(implicit)]
        location: Location,
    },
}

/// A widget's handler for `E`, with or without its context.
pub trait EventHandler<E: KeydoEvent, W: Renderable, M>: Send + Sync + 'static {
    fn call(
        &self,
        widget: &mut W,
        payload: &E::Payload,
        ctx: &mut CtxMut<'_, Of<W>>,
    ) -> PluginResult;
}

impl<E: KeydoEvent, W: Renderable, F> EventHandler<E, W, EventHandlerWithoutContext> for F
where
    F: Fn(&mut W, &E::Payload) -> PluginResult + Send + Sync + 'static,
{
    fn call(
        &self,
        widget: &mut W,
        payload: &E::Payload,
        _ctx: &mut CtxMut<'_, Of<W>>,
    ) -> PluginResult {
        (self)(widget, payload)
    }
}

impl<E: KeydoEvent, W: Renderable, F> EventHandler<E, W, EventHandlerWithContext> for F
where
    F: Fn(&mut W, &E::Payload, &mut CtxMut<'_, Of<W>>) -> PluginResult + Send + Sync + 'static,
{
    fn call(
        &self,
        widget: &mut W,
        payload: &E::Payload,
        ctx: &mut CtxMut<'_, Of<W>>,
    ) -> PluginResult {
        (self)(widget, payload, ctx)
    }
}

/// A widget's listener with its types erased.
pub trait RunnableEventListener: Send + Sync + 'static {
    fn handle_event(
        &self,
        widget: Taken<'_>,
        event_type: TypeId,
        payload: &(dyn Any + Send + Sync),
    ) -> Result<(), EventListenerError>;
}

pub(crate) struct EventListenerWrapper<E: KeydoEvent, W: Renderable, M> {
    pub(crate) _types: PhantomData<fn() -> (E, W)>,
    pub(crate) listener: Box<dyn EventHandler<E, W, M>>,
}

impl<E: KeydoEvent, W: Renderable, M: Send + Sync + 'static> RunnableEventListener
    for EventListenerWrapper<E, W, M>
{
    fn handle_event(
        &self,
        widget: Taken<'_>,
        event_type: TypeId,
        payload: &(dyn Any + Send + Sync),
    ) -> Result<(), EventListenerError> {
        let Some(payload) = payload.downcast_ref::<E::Payload>() else {
            tracing::error!("Payload type mismatch for event {event_type:?}");
            return Err(EventListenerError::PayloadTypeMismatch {
                event_type,
                location: location!(),
            });
        };
        match widget.run::<W, _>(|widget, ctx| self.listener.call(widget, payload, ctx)) {
            Some(result) => result.map_err(|source| EventListenerError::HandlerFailed {
                event_type,
                source,
                location: location!(),
            }),
            None => Err(EventListenerError::WidgetDowncast { event_type, location: location!() }),
        }
    }
}
