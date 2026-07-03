use std::any::Any;
use std::any::TypeId;
use std::marker::PhantomData;

use snafu::Location;
use snafu::Snafu;
use snafu::location;
use tracing::error;

use crate::context::ExecutionContext;
use crate::event::KeydoEvent;
use crate::plugin::PluginResult;

pub struct EventHandlerWithContext;
pub struct EventHandlerWithoutContext;

#[derive(Debug, Snafu)]
#[snafu(visibility(pub))]
pub enum EventListenerError {
    #[snafu(display(
        "Widget type mismatch for event {:?}: expected {:?}, got {:?}",
        event_type,
        expected,
        actual
    ))]
    WidgetTypeMismatch {
        event_type: TypeId,
        expected: TypeId,
        actual: TypeId,
        #[snafu(implicit)]
        location: Location,
    },

    #[snafu(display("Type mismatch for widget downcast"))]
    WidgetDowncast {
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

pub trait EventHandler<E: KeydoEvent, W: Send + Sync + 'static, M>: Send + Sync + 'static {
    fn call(
        &self,
        widget: &mut W,
        payload: &E::Payload,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginResult;
}

impl<E: KeydoEvent, W: Send + Sync + 'static, F> EventHandler<E, W, EventHandlerWithoutContext>
    for F
where
    F: Fn(&mut W, &E::Payload) -> PluginResult + Send + Sync + 'static,
{
    fn call(
        &self,
        widget: &mut W,
        payload: &E::Payload,
        _ctx: &mut dyn ExecutionContext,
    ) -> PluginResult {
        (self)(widget, payload)
    }
}

impl<E: KeydoEvent, W: Send + Sync + 'static, F> EventHandler<E, W, EventHandlerWithContext> for F
where
    F: Fn(&mut W, &E::Payload, &mut dyn ExecutionContext) -> PluginResult + Send + Sync + 'static,
{
    fn call(
        &self,
        widget: &mut W,
        payload: &E::Payload,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginResult {
        (self)(widget, payload, ctx)
    }
}

pub trait RunnableEventListener: Send + Sync + 'static {
    fn handle_event(
        &self,
        widget: &mut dyn Any,
        widget_type: TypeId,
        event_type: TypeId,
        payload: &(dyn Any + Send + Sync),
        ctx: &mut dyn ExecutionContext,
    ) -> Result<(), EventListenerError>;
}

pub(crate) struct EventListenerWrapper<E: KeydoEvent, W: Send + Sync + 'static, M> {
    pub(crate) _widget_type: PhantomData<W>,
    pub(crate) _event_type: PhantomData<E>,
    pub(crate) listener: Box<dyn EventHandler<E, W, M>>,
}

impl<E: KeydoEvent, W: Send + Sync + 'static, M: Send + Sync + 'static> RunnableEventListener
    for EventListenerWrapper<E, W, M>
{
    fn handle_event(
        &self,
        widget: &mut dyn Any,
        widget_type: TypeId,
        event_type: TypeId,
        payload: &(dyn Any + Send + Sync),
        ctx: &mut dyn ExecutionContext,
    ) -> Result<(), EventListenerError> {
        if widget_type != TypeId::of::<W>() {
            error!(
                "Widget type mismatch for event {:?}: expected {:?}, got {:?}",
                event_type,
                TypeId::of::<W>(),
                widget_type
            );
            return Err(EventListenerError::WidgetTypeMismatch {
                event_type,
                expected: TypeId::of::<W>(),
                actual: widget_type,
                location: location!(),
            });
        }

        let Some(widget) = widget.downcast_mut::<W>() else {
            error!("Type mismatch for widget downcast");
            return Err(EventListenerError::WidgetDowncast { location: location!() });
        };

        if let Some(payload) = payload.downcast_ref::<E::Payload>() {
            self.listener.call(widget, payload, ctx).map_err(|source| {
                EventListenerError::HandlerFailed { event_type, source, location: location!() }
            })
        } else {
            error!("Payload type mismatch for event {:?}", event_type);
            Err(EventListenerError::PayloadTypeMismatch { event_type, location: location!() })
        }
    }
}
