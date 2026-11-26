//! Key bindings laid over a focusable widget's own, held by state or by a floating widget.

use std::any::Any;
use std::any::TypeId;
use std::marker::PhantomData;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;

use crate::context::ExecutionContext;
use crate::keymap::BindingScope;
use crate::keymap::KeyScope;
use crate::mode::ModeId;
use crate::mode::ModeStack;
use crate::tui::widget::Focusable;
use crate::tui::widget::WidgetId;
use crate::window::FocusId;

/// State attached to a widget, whose bindings lie over the widget's while it is attached.
///
/// Bind its keys with `bind::<Self>()`; its actions, registered with
/// [`register_attachment_action!`], take `&mut self` and `&mut Self::Widget` together.
pub trait Attachment: Send + Sync + 'static {
    /// Names its bindings where they are listed.
    const TITLE: &'static str;
    type Widget: Focusable;

    /// Runs after its widget settles.
    fn settle(
        &mut self,
        _widget: &mut Self::Widget,
        _ctx: &mut dyn ExecutionContext,
    ) -> AttachmentFlow {
        AttachmentFlow::Keep
    }

    /// Runs once it is off its widget, however it came off, or once refused if it never went on.
    fn detached(self, _ctx: &mut dyn ExecutionContext)
    where
        Self: Sized,
    {
    }
}

/// Whether an attachment stays on its widget.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttachmentFlow {
    Keep,
    Detach,
}

/// How long an attachment stays on its widget. Every attachment also comes off when it detaches
/// itself, is detached through its handle, or its widget goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lifetime {
    /// While the widget stays in the mode it is in when attached. A mode pushed over that one
    /// quiets it until popped; setting any mode, that one included, ends it.
    WhileInMode,
    /// As [`Lifetime::WhileInMode`], and while the widget keeps focus.
    WhileFocusedInMode,
    /// Until detached; its bindings are live in every mode.
    UntilDetached,
}

/// Result of an attachment action handler.
pub type AttachmentActionResult = anyhow::Result<AttachmentFlow>;

type AttachmentActionFn = Arc<
    dyn Fn(
            &mut dyn Any,
            &mut dyn Focusable,
            &(dyn Any + Send + Sync),
            &mut dyn ExecutionContext,
        ) -> AttachmentActionResult
        + Send
        + Sync,
>;

/// An attachment action's handler with its types erased, given the attachment, then its widget.
#[derive(Clone)]
pub struct AttachmentActionHandler(pub AttachmentActionFn);

impl std::fmt::Debug for AttachmentActionHandler {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AttachmentActionHandler(..)")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AttachmentId(u64);

impl AttachmentId {
    pub(crate) fn next() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

/// Names one attachment of type `A`, for as long as it stays attached.
pub struct AttachmentHandle<A: Attachment> {
    id: AttachmentId,
    _marker: PhantomData<fn() -> A>,
}

impl<A: Attachment> AttachmentHandle<A> {
    pub(crate) fn new(id: AttachmentId) -> Self {
        Self { id, _marker: PhantomData }
    }

    pub fn id(&self) -> AttachmentId {
        self.id
    }
}

impl<A: Attachment> Clone for AttachmentHandle<A> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<A: Attachment> Copy for AttachmentHandle<A> {}

impl<A: Attachment> PartialEq for AttachmentHandle<A> {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl<A: Attachment> Eq for AttachmentHandle<A> {}

impl<A: Attachment> std::fmt::Debug for AttachmentHandle<A> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("AttachmentHandle").field(&self.id).finish()
    }
}

/// The target of an action that runs on an attachment of type `A` and its widget.
pub struct AttachmentTarget<A: Attachment>(PhantomData<A>);

pub trait AttachmentTargetOf {
    type Attachment: Attachment;
}

impl<A: Attachment> AttachmentTargetOf for AttachmentTarget<A> {
    type Attachment = A;
}

/// An attachment with its widget type erased.
pub(crate) trait AnyAttachment: Send + Sync {
    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
    fn settle(
        &mut self,
        widget: &mut dyn Focusable,
        ctx: &mut dyn ExecutionContext,
    ) -> AttachmentFlow;
    fn detached(self: Box<Self>, ctx: &mut dyn ExecutionContext);
}

impl<A: Attachment> AnyAttachment for A {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn settle(
        &mut self,
        widget: &mut dyn Focusable,
        ctx: &mut dyn ExecutionContext,
    ) -> AttachmentFlow {
        match widget.as_any_mut().downcast_mut::<A::Widget>() {
            Some(widget) => Attachment::settle(self, widget, ctx),
            None => {
                tracing::error!(
                    attachment = std::any::type_name::<A>(),
                    "attached to a widget of another type"
                );
                AttachmentFlow::Detach
            }
        }
    }

    fn detached(self: Box<Self>, ctx: &mut dyn ExecutionContext) {
        Attachment::detached(*self, ctx);
    }
}

/// What holds an attachment's bindings.
pub(crate) enum Body {
    /// `None` while the state is out running one of its actions or its settle.
    State { scope: KeyScope, state: Option<Box<dyn AnyAttachment>> },
    /// A floating widget. One that takes keys is bound in its own mode; one that does not binds
    /// nothing, and may be attached to another attached widget.
    Floating { widget: WidgetId, keys: bool },
}

/// One attachment on a widget.
pub struct Attached {
    pub(crate) id: AttachmentId,
    pub(crate) host: FocusId,
    pub(crate) lifetime: Lifetime,
    /// The host's mode when attached, and how many modes lay under it.
    pub(crate) mode: ModeId,
    pub(crate) depth: usize,
    /// False while a sequence typed before it was attached is still pending.
    pub(crate) joined: bool,
    pub(crate) body: Body,
}

impl Attached {
    pub(crate) fn state<A: Attachment>(
        id: AttachmentId,
        host: FocusId,
        mode: ModeId,
        lifetime: Lifetime,
        attachment: A,
    ) -> Self {
        let body = Body::State { scope: A::key_scope(), state: Some(Box::new(attachment)) };
        Self { id, host, lifetime, mode, depth: 0, joined: true, body }
    }

    pub(crate) fn floating(
        host: FocusId,
        mode: ModeId,
        lifetime: Lifetime,
        widget: WidgetId,
    ) -> Self {
        let body = Body::Floating { widget, keys: true };
        Self { id: AttachmentId::next(), host, lifetime, mode, depth: 0, joined: true, body }
    }

    pub(crate) fn floating_render_only(
        host: FocusId,
        mode: ModeId,
        lifetime: Lifetime,
        widget: WidgetId,
    ) -> Self {
        let body = Body::Floating { widget, keys: false };
        Self { id: AttachmentId::next(), host, lifetime, mode, depth: 0, joined: true, body }
    }

    /// Whether it binds keys over its host's.
    pub(crate) fn takes_keys(&self) -> bool {
        matches!(self.body, Body::State { .. } | Body::Floating { keys: true, .. })
    }

    /// Whether its host's modes still hold it; `modes` is `None` when the host is gone.
    pub(crate) fn outlived_by(&self, modes: Option<&ModeStack>) -> bool {
        let Some(modes) = modes else { return true };
        match self.lifetime {
            Lifetime::WhileInMode | Lifetime::WhileFocusedInMode => {
                modes.at_depth(self.depth) != Some(self.mode)
            }
            Lifetime::UntilDetached => false,
        }
    }

    /// Whether its bindings are live over a host in `modes`.
    pub(crate) fn live_in(&self, modes: &ModeStack) -> bool {
        self.joined
            && match self.lifetime {
                Lifetime::WhileInMode | Lifetime::WhileFocusedInMode => {
                    modes.depth() == self.depth && modes.current() == self.mode
                }
                Lifetime::UntilDetached => true,
            }
    }

    pub(crate) fn attachment_type(&self) -> Option<TypeId> {
        match &self.body {
            Body::State { scope: KeyScope::Attachment { attachment_type, .. }, .. } => {
                Some(*attachment_type)
            }
            Body::State { scope: KeyScope::Mode { .. }, .. } | Body::Floating { .. } => None,
        }
    }

    pub(crate) fn floating_widget(&self) -> Option<WidgetId> {
        match self.body {
            Body::Floating { widget, .. } => Some(widget),
            Body::State { .. } => None,
        }
    }

    pub(crate) fn downcast_ref<A: Attachment>(&self) -> Option<&A> {
        match &self.body {
            Body::State { state: Some(state), .. } => state.as_any().downcast_ref::<A>(),
            _ => None,
        }
    }
}

/// Registers an attachment action, whose handler takes the attachment and its widget.
#[macro_export]
macro_rules! register_attachment_action {
    ($action:ty, $handler:path) => {
        #[allow(non_upper_case_globals)]
        const _: () = {
            type __Attachment = <<$action as $crate::action::KeydoAction>::Target as $crate::attachment::AttachmentTargetOf>::Attachment;
            type __Widget = <__Attachment as $crate::attachment::Attachment>::Widget;

            $crate::action::__inventory::submit! {
                $crate::action::WidgetActionRegistration {
                    register: |builder: &mut $crate::action::ActionRegistryBuilder| {
                        let handler = $crate::attachment::AttachmentActionHandler(::std::sync::Arc::new(
                            |attachment: &mut dyn ::std::any::Any,
                             widget: &mut dyn $crate::tui::widget::Focusable,
                             payload: &(dyn ::std::any::Any + Send + Sync),
                             ctx: &mut dyn $crate::context::ExecutionContext| {
                                let Some(payload) = payload.downcast_ref::<<$action as $crate::action::KeydoAction>::Params>() else {
                                    return Err($crate::action::__anyhow::anyhow!(
                                        "Action payload type mismatch for {}",
                                        <$action as $crate::action::KeydoAction>::ID
                                    ));
                                };
                                let Some(attachment) = attachment.downcast_mut::<__Attachment>() else {
                                    return Err($crate::action::__anyhow::anyhow!(
                                        "Attachment type mismatch for {}",
                                        <$action as $crate::action::KeydoAction>::ID
                                    ));
                                };
                                let Some(widget) = widget.as_any_mut().downcast_mut::<__Widget>() else {
                                    return Err($crate::action::__anyhow::anyhow!(
                                        "Widget type mismatch for {}",
                                        <$action as $crate::action::KeydoAction>::ID
                                    ));
                                };
                                $handler(attachment, widget, payload, ctx)
                            },
                        ));
                        builder.register_attachment_action::<$action>(handler)
                    },
                }
            }
        };
    };
}
