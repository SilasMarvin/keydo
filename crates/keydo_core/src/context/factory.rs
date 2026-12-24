//! How the runner makes every context it hands out.

use std::any::Any;
use std::any::TypeId;

use ratatui::buffer::Buffer;

use super::Call;
use super::Ctx;
use super::CtxMut;
use super::Effects;
use super::Global;
use super::InWindow;
use super::Rt;
use super::RuntimeEnv;
use super::Taken;
use super::Target;
use super::WindowAt;
use super::WindowLookup;
use crate::attachment::AttachmentFlow;
use crate::attachment::AttachmentId;
use crate::dispatch::DispatchBus;
use crate::keymap::KeyChord;
use crate::tui::widget::Focus;
use crate::tui::widget::WidgetId;
use crate::window::ActiveClaim;
use crate::window::Window;
use crate::window::WindowId;
use crate::window::WindowLayout;
use crate::window::WindowOp;

/// What a call queued, for the caller to apply once it is done.
pub type Queued = Vec<(WindowId, WindowOp)>;

/// Makes the contexts the runtime hands out. Each runs with the config as it is when the call
/// starts. Only the runner and the test stage make one, through the `runner` and `test-support`
/// features; those are enforced when a plugin is checked on its own, not in an assembled build.
#[doc(hidden)]
pub struct CtxFactory<'a> {
    env: &'a RuntimeEnv,
    dispatch: &'a DispatchBus,
    lookup: &'a dyn WindowLookup,
}

impl<'a> CtxFactory<'a> {
    #[cfg(any(feature = "runner", feature = "test-support", test))]
    pub fn new(
        env: &'a RuntimeEnv,
        dispatch: &'a DispatchBus,
        lookup: &'a dyn WindowLookup,
    ) -> Self {
        Self { env, dispatch, lookup }
    }

    fn call(&self) -> Call<'a> {
        Call::new(self.env, self.dispatch, self.lookup)
    }

    /// Runs `run` for no window. Ops are returned rather than applied, so a caller running
    /// several handlers can apply once at the end.
    pub fn windowless<R>(&self, run: impl FnOnce(&mut CtxMut<'_, Global>) -> R) -> (R, Queued) {
        let call = self.call();
        let mut effects = Effects::default();
        let result = run(&mut CtxMut::new(Ctx::windowless(Rt { call: &call }), &mut effects));
        (result, effects.pending)
    }

    /// Runs `run` for `window`, nothing detached.
    pub fn in_window<R>(
        &self,
        window: &Window,
        run: impl FnOnce(&mut CtxMut<'_, InWindow>) -> R,
    ) -> (R, Queued) {
        let call = self.call();
        let mut effects = Effects::default();
        let ctx = Ctx::at(Rt { call: &call }, WindowAt::outside_a_pass(window), ());
        let result = run(&mut CtxMut::new(ctx, &mut effects));
        (result, effects.pending)
    }

    /// What a part in `window` reads, outside any layout pass.
    pub fn read<R>(&self, window: &Window, run: impl FnOnce(Ctx<'_, InWindow>) -> R) -> R {
        let call = self.call();
        run(Ctx::at(Rt { call: &call }, WindowAt::outside_a_pass(window), ()))
    }

    /// Runs `run` on the widget `id`, out of its slot. `None` if it is not in the window.
    pub fn with_widget<R>(
        &self,
        window: &mut Window,
        id: WidgetId,
        run: impl FnOnce(Taken<'_>) -> R,
    ) -> Option<(R, Queued)> {
        let call = self.call();
        let rt = Rt { call: &call };
        window.with_detached(rt, id, |taken, window| {
            let mut effects = Effects::default();
            let result = run(taken.target(rt, window, &mut effects));
            (result, effects.pending)
        })
    }

    /// [`Self::with_widget`] on a focus widget. `None` if it is not in the window or takes no
    /// keys.
    pub fn with_focus_widget<R>(
        &self,
        window: &mut Window,
        id: WidgetId,
        run: impl FnOnce(Target<'_, Focus>) -> R,
    ) -> Option<(R, Queued)> {
        let (result, ops) = self.with_widget(window, id, |taken| match taken {
            Taken::Focus(target) => Some(run(target)),
            Taken::RenderOnly(_) => None,
        })?;
        // `ops` is empty on the render-only path: `run` never ran.
        Some((result?, ops))
    }

    /// Hands `chord` to the claim on `window`'s next key, which may claim the one after.
    pub fn feed_claim(&self, window: &mut Window, chord: KeyChord) -> (anyhow::Result<()>, Queued) {
        let Some(ActiveClaim { claimant, action, mut keys, claim }) = window.take_claim() else {
            return (Ok(()), Queued::new());
        };
        keys.keys.push(chord.clone());
        let displaced = window.set_keys_in_flight(Some(keys));
        let taken = self.with_focus_widget(window, claimant, |widget| (claim.take)(widget, chord));
        let fed = match taken {
            Some((Ok(next), ops)) => {
                if let Some(next) = next {
                    window.claim_key(claimant, action, next);
                }
                (Ok(()), ops)
            }
            Some((Err(err), ops)) => (Err(err), ops),
            None => {
                tracing::warn!(widget_id = %claimant, "claim dropped: its widget is gone");
                (Ok(()), Queued::new())
            }
        };
        window.set_keys_in_flight(displaced);
        fed
    }

    /// Runs `run` on the attachment `id` names and on its widget, taking it off when `run`
    /// detaches it. `None` when there is no such attachment of `attachment_type`.
    pub fn with_attachment(
        &self,
        window: &mut Window,
        id: AttachmentId,
        attachment_type: TypeId,
        run: impl FnOnce(&mut dyn Any, Target<'_, Focus>) -> anyhow::Result<AttachmentFlow>,
    ) -> Option<(anyhow::Result<AttachmentFlow>, Queued)> {
        let host = window.attachment_host(id, attachment_type)?;
        let mut state = window.take_attached_state(id)?;
        let dispatched = self
            .with_focus_widget(window, host.widget_id(), |target| run(state.as_any_mut(), target));
        let flow = match &dispatched {
            Some((Ok(flow), _)) => *flow,
            Some((Err(_), _)) | None => AttachmentFlow::Keep,
        };
        window.restore_attached_state(id, state, flow);
        dispatched
    }

    /// Where everything in `window` goes, as it stands.
    pub fn layout(&self, window: &Window) -> WindowLayout {
        let call = self.call();
        window.layout(Rt { call: &call })
    }

    /// Lays `window` out as it stands and draws it into `buffer`, returning the layout it drew.
    pub fn draw<'w>(&self, window: &'w mut Window, buffer: &mut Buffer) -> &'w WindowLayout {
        let call = self.call();
        window.draw(Rt { call: &call }, buffer)
    }
}
