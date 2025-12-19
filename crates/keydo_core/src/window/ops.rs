use std::any::TypeId;
use std::marker::PhantomData;

use ratatui::layout::Rect;

use crate::buffer::BufferId;
use crate::buffer::BufferMap;
use crate::event::EventQueue;
use crate::event::KeydoEvent;
use crate::settings::GlobalSettings;
use crate::tui::widget::DockPosition;
use crate::tui::widget::FocusWidget;
use crate::tui::widget::RenderWidget;
use crate::tui::widget::WidgetId;
use crate::tui::widget::WidgetNode;
use crate::window::ActiveWidget;
use crate::window::FocusHandle;
use crate::window::RenderHandle;
use crate::window::Window;
use crate::window::commands::WindowCommand;
use crate::window::listener::EventHandler;
use crate::window::listener::EventListenerWrapper;
use crate::window::listener::RunnableEventListener;
use crate::window::snapshot::WindowSnapshot;

pub trait WindowOps: Sized {
    fn snapshot(&self) -> WindowSnapshot;

    fn add_docked_render<T: RenderWidget>(
        &mut self,
        widget: T,
        position: DockPosition,
        size: u16,
        priority: u8,
    ) -> RenderHandle<T>;

    fn add_docked_focus<M: crate::mode::Mode>(
        &mut self,
        widget: M::Widget,
        position: DockPosition,
        size: u16,
        priority: u8,
    ) -> FocusHandle<M::Widget>;

    fn add_floating_render<T: RenderWidget>(
        &mut self,
        widget: T,
        z_index: u8,
        area_calc: Box<dyn Fn(Rect) -> Rect + Send + Sync + 'static>,
    ) -> RenderHandle<T>;

    fn add_floating_focus<M: crate::mode::Mode>(
        &mut self,
        widget: M::Widget,
        z_index: u8,
        area_calc: Box<dyn Fn(Rect) -> Rect + Send + Sync + 'static>,
    ) -> FocusHandle<M::Widget>;

    fn set_main_focus<M: crate::mode::Mode>(&mut self, widget: M::Widget)
    -> FocusHandle<M::Widget>;
    fn remove_widget(&mut self, widget_id: WidgetId);
    fn set_focus<M: crate::mode::Mode>(
        &mut self,
        handle: FocusHandle<M::Widget>,
    ) -> anyhow::Result<()>;
    fn clear_focus(&mut self);
    fn set_active_buffer(&mut self, buffer_id: BufferId);

    fn on<E: KeydoEvent>(&mut self) -> WindowEventBinder<'_, Self, E> {
        WindowEventBinder { ops: self, _marker: PhantomData }
    }

    fn register_listener(
        &mut self,
        event_type: TypeId,
        widget_id: WidgetId,
        widget_type: TypeId,
        listener: Box<dyn RunnableEventListener>,
    );

    fn unregister_listener(&mut self, event_type: TypeId, widget_id: WidgetId);

    fn off<E: KeydoEvent>(&mut self, widget_id: WidgetId) {
        self.unregister_listener(TypeId::of::<E>(), widget_id);
    }
}

pub struct ImmediateWindowOps<'a> {
    window: &'a mut Window,
    buffers: &'a mut BufferMap,
    settings: &'a GlobalSettings,
    events: &'a mut EventQueue,
}

impl<'a> ImmediateWindowOps<'a> {
    pub fn new(
        window: &'a mut Window,
        buffers: &'a mut BufferMap,
        settings: &'a GlobalSettings,
        events: &'a mut EventQueue,
    ) -> Self {
        Self { window, buffers, settings, events }
    }
}

impl WindowOps for ImmediateWindowOps<'_> {
    fn snapshot(&self) -> WindowSnapshot {
        WindowSnapshot::new(self.window)
    }

    fn add_docked_render<T: RenderWidget>(
        &mut self,
        widget: T,
        position: DockPosition,
        size: u16,
        priority: u8,
    ) -> RenderHandle<T> {
        let widget_id = rand::random();
        self.window.add_docked_widget_with_id(
            widget_id,
            WidgetNode::Render(Box::new(widget)),
            position,
            size,
            priority,
            None,
        );
        RenderHandle::new(widget_id)
    }

    fn add_docked_focus<M: crate::mode::Mode>(
        &mut self,
        widget: M::Widget,
        position: DockPosition,
        size: u16,
        priority: u8,
    ) -> FocusHandle<M::Widget> {
        let widget_id = rand::random();
        self.window.add_docked_widget_with_id(
            widget_id,
            WidgetNode::Focus(Box::new(widget)),
            position,
            size,
            priority,
            Some(crate::mode::ModeId::new(M::ID)),
        );
        FocusHandle::new(widget_id)
    }

    fn add_floating_render<T: RenderWidget>(
        &mut self,
        widget: T,
        z_index: u8,
        area_calc: Box<dyn Fn(Rect) -> Rect + Send + Sync + 'static>,
    ) -> RenderHandle<T> {
        let widget_id = rand::random();
        self.window.add_floating_widget_with_id(
            widget_id,
            WidgetNode::Render(Box::new(widget)),
            z_index,
            area_calc,
            None,
        );
        RenderHandle::new(widget_id)
    }

    fn add_floating_focus<M: crate::mode::Mode>(
        &mut self,
        widget: M::Widget,
        z_index: u8,
        area_calc: Box<dyn Fn(Rect) -> Rect + Send + Sync + 'static>,
    ) -> FocusHandle<M::Widget> {
        let widget_id = rand::random();
        self.window.add_floating_widget_with_id(
            widget_id,
            WidgetNode::Focus(Box::new(widget)),
            z_index,
            area_calc,
            Some(crate::mode::ModeId::new(M::ID)),
        );
        FocusHandle::new(widget_id)
    }

    fn set_main_focus<M: crate::mode::Mode>(
        &mut self,
        widget: M::Widget,
    ) -> FocusHandle<M::Widget> {
        let widget_id = rand::random();
        self.window.set_main_widget(
            widget_id,
            WidgetNode::Focus(Box::new(widget)),
            Some(crate::mode::ModeId::new(M::ID)),
        );
        FocusHandle::new(widget_id)
    }

    fn remove_widget(&mut self, widget_id: WidgetId) {
        self.window.remove_widget(widget_id);
    }

    fn set_focus<M: crate::mode::Mode>(
        &mut self,
        handle: FocusHandle<M::Widget>,
    ) -> anyhow::Result<()> {
        self.window.set_focus::<M>(handle)
    }

    fn clear_focus(&mut self) {
        self.window.clear_focus();
    }

    fn set_active_buffer(&mut self, buffer_id: BufferId) {
        if let Some(buffer) = self.buffers.get(&buffer_id).cloned() {
            let _ = self.window.set_active_buffer(buffer, self.events, self.settings);
        }
    }

    fn register_listener(
        &mut self,
        event_type: TypeId,
        widget_id: WidgetId,
        widget_type: TypeId,
        listener: Box<dyn RunnableEventListener>,
    ) {
        self.window.register_listener(event_type, widget_id, widget_type, listener);
    }

    fn unregister_listener(&mut self, event_type: TypeId, widget_id: WidgetId) {
        self.window.unregister_listener(event_type, widget_id);
    }
}

pub struct StagedWindowOps<'a> {
    snapshot: &'a mut WindowSnapshot,
    commands: &'a mut Vec<WindowCommand>,
}

impl<'a> StagedWindowOps<'a> {
    pub fn new(snapshot: &'a mut WindowSnapshot, commands: &'a mut Vec<WindowCommand>) -> Self {
        Self { snapshot, commands }
    }

    fn stage_with_id(&mut self, widget_id: WidgetId, command: WindowCommand) -> WidgetId {
        self.commands.push(command);
        widget_id
    }
}

impl WindowOps for StagedWindowOps<'_> {
    fn snapshot(&self) -> WindowSnapshot {
        self.snapshot.clone()
    }

    fn add_docked_render<T: RenderWidget>(
        &mut self,
        widget: T,
        position: DockPosition,
        size: u16,
        priority: u8,
    ) -> RenderHandle<T> {
        let widget_id = rand::random();
        RenderHandle::new(self.stage_with_id(
            widget_id,
            WindowCommand::AddDocked {
                widget_id,
                widget: WidgetNode::Render(Box::new(widget)),
                position,
                size,
                priority,
                mode: None,
            },
        ))
    }

    fn add_docked_focus<M: crate::mode::Mode>(
        &mut self,
        widget: M::Widget,
        position: DockPosition,
        size: u16,
        priority: u8,
    ) -> FocusHandle<M::Widget> {
        let widget_id = rand::random();
        let mode = crate::mode::ModeId::new(M::ID);
        FocusHandle::new(self.stage_with_id(
            widget_id,
            WindowCommand::AddDocked {
                widget_id,
                widget: WidgetNode::Focus(Box::new(widget)),
                position,
                size,
                priority,
                mode: Some(mode),
            },
        ))
    }

    fn add_floating_render<T: RenderWidget>(
        &mut self,
        widget: T,
        z_index: u8,
        area_calc: Box<dyn Fn(Rect) -> Rect + Send + Sync + 'static>,
    ) -> RenderHandle<T> {
        let widget_id = rand::random();
        RenderHandle::new(self.stage_with_id(
            widget_id,
            WindowCommand::AddFloating {
                widget_id,
                widget: WidgetNode::Render(Box::new(widget)),
                z_index,
                area_calc,
                mode: None,
            },
        ))
    }

    fn add_floating_focus<M: crate::mode::Mode>(
        &mut self,
        widget: M::Widget,
        z_index: u8,
        area_calc: Box<dyn Fn(Rect) -> Rect + Send + Sync + 'static>,
    ) -> FocusHandle<M::Widget> {
        let widget_id = rand::random();
        let mode = crate::mode::ModeId::new(M::ID);
        FocusHandle::new(self.stage_with_id(
            widget_id,
            WindowCommand::AddFloating {
                widget_id,
                widget: WidgetNode::Focus(Box::new(widget)),
                z_index,
                area_calc,
                mode: Some(mode),
            },
        ))
    }

    fn set_main_focus<M: crate::mode::Mode>(
        &mut self,
        widget: M::Widget,
    ) -> FocusHandle<M::Widget> {
        let widget_id = rand::random();
        self.snapshot.main_widget = None;
        let mode = crate::mode::ModeId::new(M::ID);
        FocusHandle::new(self.stage_with_id(
            widget_id,
            WindowCommand::SetMain {
                widget_id,
                widget: WidgetNode::Focus(Box::new(widget)),
                mode: Some(mode),
            },
        ))
    }

    fn remove_widget(&mut self, widget_id: WidgetId) {
        if self.snapshot.main_widget.as_ref().is_some_and(|widget| widget.id == widget_id) {
            self.snapshot.main_widget = None;
        }
        self.commands.push(WindowCommand::RemoveWidget { widget_id });
        if self.snapshot.focused_widget.as_ref().is_some_and(|widget| widget.id == widget_id) {
            self.clear_focus();
        }
    }

    fn set_focus<M: crate::mode::Mode>(
        &mut self,
        handle: FocusHandle<M::Widget>,
    ) -> anyhow::Result<()> {
        self.snapshot.focused_widget = Some(ActiveWidget {
            id: handle.id(),
            widget_type: TypeId::of::<M::Widget>(),
            mode: crate::mode::ModeId::new(M::ID),
        });
        self.commands.push(WindowCommand::SetFocus {
            widget_id: handle.id(),
            mode: crate::mode::ModeId::new(M::ID),
        });
        Ok(())
    }

    fn clear_focus(&mut self) {
        self.snapshot.focused_widget = None;
        self.commands.push(WindowCommand::ClearFocus);
    }

    fn set_active_buffer(&mut self, buffer_id: BufferId) {
        self.snapshot.active_buffer_id = Some(buffer_id);
        self.commands.push(WindowCommand::SetActiveBuffer { buffer_id });
    }

    fn register_listener(
        &mut self,
        event_type: TypeId,
        widget_id: WidgetId,
        widget_type: TypeId,
        listener: Box<dyn RunnableEventListener>,
    ) {
        self.commands.push(WindowCommand::RegisterListener {
            event_type,
            widget_id,
            widget_type,
            listener,
        });
    }

    fn unregister_listener(&mut self, event_type: TypeId, widget_id: WidgetId) {
        self.commands.push(WindowCommand::UnregisterListener { event_type, widget_id });
    }
}

pub struct WindowEventBinder<'ops, O: WindowOps, E: KeydoEvent> {
    ops: &'ops mut O,
    _marker: PhantomData<E>,
}

impl<'ops, O: WindowOps, E: KeydoEvent> WindowEventBinder<'ops, O, E> {
    pub fn target_render<W: RenderWidget>(
        self,
        handle: RenderHandle<W>,
    ) -> WindowEventBinderWithTarget<'ops, O, E, W> {
        WindowEventBinderWithTarget {
            ops: self.ops,
            widget_id: handle.id(),
            widget_type: handle.widget_type_id(),
            _marker: PhantomData,
        }
    }

    pub fn target_focus<W: FocusWidget>(
        self,
        handle: FocusHandle<W>,
    ) -> WindowEventBinderWithTarget<'ops, O, E, W> {
        WindowEventBinderWithTarget {
            ops: self.ops,
            widget_id: handle.id(),
            widget_type: handle.widget_type_id(),
            _marker: PhantomData,
        }
    }
}

pub struct WindowEventBinderWithTarget<'ops, O: WindowOps, E: KeydoEvent, W: Send + Sync + 'static>
{
    ops: &'ops mut O,
    widget_id: WidgetId,
    widget_type: TypeId,
    _marker: PhantomData<(E, W)>,
}

impl<'ops, O: WindowOps, E: KeydoEvent, W: Send + Sync + 'static>
    WindowEventBinderWithTarget<'ops, O, E, W>
{
    pub fn call<H, M>(self, handler: H)
    where
        M: Send + Sync + 'static,
        H: EventHandler<E, W, M>,
    {
        let event_type = TypeId::of::<E>();
        let wrapper: EventListenerWrapper<E, W, M> = EventListenerWrapper {
            _widget_type: PhantomData,
            _event_type: PhantomData,
            listener: Box::new(handler),
        };
        self.ops.register_listener(event_type, self.widget_id, self.widget_type, Box::new(wrapper));
    }
}
