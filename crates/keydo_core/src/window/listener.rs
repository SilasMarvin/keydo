use std::any::Any;
use std::any::TypeId;
use std::marker::PhantomData;

use anyhow::bail;

use crate::event::KeydoEvent;
use crate::plugin::PluginResult;
use crate::tui::widget::InputContext;

pub struct EventHandlerWithContext;
pub struct EventHandlerWithoutContext;

pub trait EventHandler<E: KeydoEvent, W: Send + Sync + 'static, M>: Send + Sync + 'static {
    fn call(&self, widget: &mut W, payload: &E::Payload, ctx: &mut InputContext) -> PluginResult;
}

impl<E: KeydoEvent, W: Send + Sync + 'static, F> EventHandler<E, W, EventHandlerWithoutContext>
    for F
where
    F: Fn(&mut W, &E::Payload) -> PluginResult + Send + Sync + 'static,
{
    fn call(&self, widget: &mut W, payload: &E::Payload, _ctx: &mut InputContext) -> PluginResult {
        (self)(widget, payload)
    }
}

impl<E: KeydoEvent, W: Send + Sync + 'static, F> EventHandler<E, W, EventHandlerWithContext> for F
where
    F: Fn(&mut W, &E::Payload, &mut InputContext) -> PluginResult + Send + Sync + 'static,
{
    fn call(&self, widget: &mut W, payload: &E::Payload, ctx: &mut InputContext) -> PluginResult {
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
        ctx: &mut InputContext,
    ) -> PluginResult;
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
        ctx: &mut InputContext,
    ) -> PluginResult {
        if widget_type != TypeId::of::<W>() {
            bail!(
                "Widget type mismatch for event {:?}: expected {:?}, got {:?}",
                event_type,
                TypeId::of::<W>(),
                widget_type
            );
        }

        let Some(widget) = widget.downcast_mut::<W>() else {
            bail!("Type mismatch for widget downcast")
        };

        if let Some(payload) = payload.downcast_ref::<E::Payload>() {
            self.listener.call(widget, payload, ctx)
        } else {
            bail!("Payload type mismatch for event {:?}", event_type);
        }
    }
}
