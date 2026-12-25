//! Keys and other terminal input: matched against the window's keymap, or handed to the action
//! waiting for the next key, then run.

use super::*;

impl Runner {
    pub(super) fn handle_term(
        &mut self,
        window_id: WindowId,
        term_event: CrosstermEvent,
    ) -> Result<(), RunnerError> {
        let dispatch = self.bus();
        if let CrosstermEvent::FocusGained = term_event {
            self.buffer_watcher.sweep();
        }
        let active = match term_event {
            CrosstermEvent::FocusGained => Some(true),
            CrosstermEvent::FocusLost => Some(false),
            _ => None,
        };
        if let Some(active) = active
            && let Some(state) = self.windows.get_mut(&window_id)
        {
            state.window.set_active(active);
        }
        if let CrosstermEvent::Resize(width, height) = term_event {
            let window_state =
                self.windows.get_mut(&window_id).context(UnknownWindowSnafu { window_id })?;
            window_state.window.set_size(width, height);
            self.process_event(
                window_id,
                &AnyEvent::new_in::<TerminalEvent>(
                    window_id,
                    TerminalInputEvent { input: term_event },
                ),
                &dispatch,
            )?;
            return Ok(());
        }

        let pressed = match term_event {
            CrosstermEvent::Key(key) if key.kind != KeyEventKind::Release => Some(key),
            _ => None,
        };
        let Some(key) = pressed else {
            self.process_event(
                window_id,
                &AnyEvent::new_in::<TerminalEvent>(
                    window_id,
                    TerminalInputEvent { input: term_event },
                ),
                &dispatch,
            )?;
            return Ok(());
        };
        let chord = KeyChord::from_crossterm(&key);

        let claiming =
            self.windows.get(&window_id).and_then(|state| state.window.claiming_action());
        if let Some(action) = claiming {
            match chord {
                Some(chord) => self.run_active_claim(window_id, action, chord, &dispatch)?,
                None => self.process_event(
                    window_id,
                    &AnyEvent::new_in::<TerminalEvent>(
                        window_id,
                        TerminalInputEvent { input: term_event },
                    ),
                    &dispatch,
                )?,
            }
            return Ok(());
        }

        let outcomes = {
            let window_state =
                self.windows.get_mut(&window_id).context(UnknownWindowSnafu { window_id })?;
            let active = window_state.window.focused_widget();
            let mode = active.mode();
            let counts = mode.counts();
            let trie = window_state.window.keymap(self.env.keymaps());
            window_state.window.on_key(chord, term_event, &trie, mode, counts)
        };

        for outcome in outcomes {
            let result = match outcome {
                KeyOutcome::Replay(event) => self.process_event(
                    window_id,
                    &AnyEvent::new_in::<TerminalEvent>(
                        window_id,
                        TerminalInputEvent { input: event },
                    ),
                    &dispatch,
                ),
                KeyOutcome::Invoke { invocation, pending_keys } => {
                    self.with_keys_in_flight(window_id, pending_keys, |runner| {
                        runner.run_keybind(window_id, invocation, &dispatch)
                    })
                }
            };
            if let Err(err) = result {
                tracing::error!(
                    "Could not act on the input in window {window_id}: {}",
                    with_causes(&err)
                );
            }
        }

        Ok(())
    }

    /// Runs `run` with `keys` reported as `window_id`'s pending keys.
    pub(super) fn with_keys_in_flight<R>(
        &mut self,
        window_id: WindowId,
        keys: PendingKeysSnapshot,
        run: impl FnOnce(&mut Self) -> R,
    ) -> R {
        let displaced = self
            .windows
            .get_mut(&window_id)
            .and_then(|window_state| window_state.window.set_keys_in_flight(Some(keys)));
        let result = run(self);
        if let Some(window_state) = self.windows.get_mut(&window_id) {
            window_state.window.set_keys_in_flight(displaced);
        }
        result
    }

    pub(super) fn run_keybind(
        &mut self,
        window_id: WindowId,
        invocation: BindingInvocation,
        dispatch: &DispatchBus,
    ) -> Result<(), RunnerError> {
        match invocation {
            BindingInvocation::Action(invocation) => {
                self.run_action_invocation(window_id, &invocation, dispatch)
            }
            BindingInvocation::Inline(handler) => {
                let factory = CtxFactory::new(&self.env, dispatch, &self.windows);
                let window_state =
                    self.windows.get(&window_id).context(UnknownWindowSnafu { window_id })?;
                // Inline keybinds run against the full window (nothing detached).
                let (result, ops) = factory.in_window(&window_state.window, |ctx| {
                    handler(ctx).context(InlineKeybindingSnafu)
                });
                self.apply_queued_ops(ops).ok();
                self.settle_widgets(window_id);
                result
            }
        }
    }

    fn process_event(
        &mut self,
        window_id: WindowId,
        event: &AnyEvent,
        dispatch: &DispatchBus,
    ) -> Result<(), RunnerError> {
        let result = self.deliver_event(window_id, event, dispatch);
        self.settle_widgets(window_id);
        result.map(|_| ())
    }

    /// Delivers an event to the window it is addressed to; true when that window needs a repaint.
    pub(super) fn deliver_addressed(&mut self, window_id: WindowId, event: &AnyEvent) -> bool {
        // Sent while the window was open and handled after it closed: nothing is left to tell.
        if !self.windows.contains_key(&window_id) {
            tracing::debug!(%window_id, event = event.name(), "event for a closed window");
            return false;
        }
        let dispatch = self.bus();
        let delivered = self.deliver_event(window_id, event, &dispatch);
        // A window no widget took the event in and no handler wrote into is left as it was.
        let touched = !matches!(delivered, Ok(false)) || self.written_to.contains(&window_id);
        if touched {
            self.settle_widgets(window_id);
        }
        match delivered {
            Ok(_) => touched && self.windows.contains_key(&window_id),
            Err(err) => {
                tracing::error!(
                    "Could not deliver the event in window {window_id}: {}",
                    with_causes(&err)
                );
                false
            }
        }
    }

    /// Runs plugins' handlers and then the window's widgets; `Ok(true)` when a widget took it.
    fn deliver_event(
        &mut self,
        window_id: WindowId,
        event: &AnyEvent,
        dispatch: &DispatchBus,
    ) -> Result<bool, RunnerError> {
        let window_state =
            self.windows.get(&window_id).context(UnknownWindowSnafu { window_id })?;

        // Plugin event handlers run against the full window (nothing detached).
        let factory = CtxFactory::new(&self.env, dispatch, &self.windows);
        let plugins = &mut self.plugins;
        let (plugin_event_result, ops) = factory.in_window(&window_state.window, |ctx| {
            for plugin in plugins.plugins_mut().iter_mut() {
                let ctx = EventCtx::InWindow(&mut *ctx);
                if let Err(err) =
                    plugin.handle_event(event.event_type(), event.erased_payload(), ctx)
                {
                    match err {
                        PluginDispatchError::EventHandlerFailed { event_name, source, .. } => {
                            return Err(RunnerError::PluginEvent {
                                event_name,
                                source,
                                location: location!(),
                            });
                        }
                        _ => {
                            return Err(RunnerError::PluginDispatch {
                                source: Box::new(err),
                                location: location!(),
                            });
                        }
                    }
                }
            }
            Ok(())
        });
        self.apply_queued_ops(ops).ok();
        plugin_event_result?;
        // A widget is placed and run against text its window's editor has followed.
        self.follow_edits();

        // Held aside for the call: a widget of it is detached while it runs.
        let mut window_state =
            self.windows.remove(&window_id).context(UnknownWindowSnafu { window_id })?;
        let factory = CtxFactory::new(&self.env, dispatch, &self.windows);
        let (dispatched, ops) = window_state.window.dispatch_widget_event(event, &factory);
        self.windows.insert(window_id, window_state);
        self.apply_queued_ops(ops).ok();
        Ok(dispatched?)
    }

    fn resolve_dispatch_target(
        window: &Window,
        dispatch: WidgetDispatch,
        action: ActionId,
    ) -> Result<ActiveWidget, RunnerError> {
        Ok(match dispatch {
            WidgetDispatch::Focused => window.focused_widget(),
            WidgetDispatch::Widget(id) => window
                .active_widget_optional(id)
                .context(MissingWidgetForActionSnafu { action, widget_id: id.widget_id() })?,
            WidgetDispatch::Attachment(_) => return AttachmentDispatchSnafu { action }.fail(),
        })
    }

    pub(super) fn dispatch_invocation(
        &mut self,
        window_id: WindowId,
        invocation: &ActionInvocation,
        dispatch: &DispatchBus,
    ) -> Result<(), RunnerError> {
        // Held aside for the call: a widget action detaches a widget of this window.
        let mut window_state =
            self.windows.remove(&window_id).context(UnknownWindowSnafu { window_id })?;
        let mut queued = Vec::new();
        let outcome = self.run_invocation(&mut window_state, invocation, dispatch, &mut queued);
        self.windows.insert(window_id, window_state);
        let applied = self.apply_queued_ops(queued).context(WindowCommandsSnafu);
        outcome.and(applied)
    }

    /// Runs `invocation` against a taken-out window, filling `queued` on the error path too.
    fn run_invocation(
        &mut self,
        window_state: &mut WindowState,
        invocation: &ActionInvocation,
        dispatch: &DispatchBus,
        queued: &mut Vec<(WindowId, WindowOp)>,
    ) -> Result<(), RunnerError> {
        let registered = self
            .env
            .actions()
            .get(&invocation.action())
            .context(UnknownActionSnafu { action: invocation.action() })?;

        let factory = CtxFactory::new(&self.env, dispatch, &self.windows);

        let payload = invocation.params().evaluate();

        ensure!(
            payload.as_ref().type_id() == registered.params_type(),
            PayloadTypeMismatchSnafu {
                action: invocation.action(),
                expected: registered.params_name,
            }
        );

        match &registered.kind {
            ActionKind::Plugin { .. } => {
                // Resolved before the context opens: nothing has been queued yet,
                // so failing here has nothing to apply.
                let plugin =
                    self.plugins.plugin_mut_for_action(invocation.action()).ok_or_else(|| {
                        RunnerError::PluginAction {
                            action: invocation.action(),
                            source: anyhow::anyhow!("No plugin registered for action"),
                            location: location!(),
                        }
                    })?;

                // Plugin action handlers run against the full window.
                let (handle_result, ops) = factory.in_window(&window_state.window, |ctx| {
                    plugin.handle_action(&invocation.action(), payload.as_ref(), ctx).map_err(
                        |err| match err {
                            PluginDispatchError::ActionHandlerFailed { source, .. } => {
                                RunnerError::PluginAction {
                                    action: invocation.action(),
                                    source,
                                    location: location!(),
                                }
                            }
                            _ => RunnerError::PluginDispatch {
                                source: Box::new(err),
                                location: location!(),
                            },
                        },
                    )
                });
                queued.extend(ops);
                handle_result?;

                Ok(())
            }
            ActionKind::Widget(handlers) => {
                let widget_dispatch = invocation
                    .dispatch()
                    .or(registered.default_dispatch())
                    .context(MissingDispatchSnafu { action: invocation.action() })?;
                let target = Self::resolve_dispatch_target(
                    &window_state.window,
                    widget_dispatch,
                    invocation.action(),
                )?;

                let handler = handlers.handler(target.widget_type(), target.mode()).context(
                    WidgetActionWrongContextSnafu {
                        action: invocation.action(),
                        mode: target.mode(),
                        widget_name: target.widget_name(),
                    },
                )?;

                let dispatched =
                    factory.with_focus_widget(&mut window_state.window, target.id(), |widget| {
                        handler.call(widget, payload.as_ref())
                    });
                let Some((result, ops)) = dispatched else {
                    return MissingWidgetForActionSnafu {
                        action: invocation.action(),
                        widget_id: target.id(),
                    }
                    .fail();
                };

                queued.extend(ops);
                let claim = result.context(WidgetActionSnafu { action: invocation.action() })?;

                if let Some(claim) = claim {
                    window_state.window.claim_key(target.id(), invocation.action(), claim);
                }

                Ok(())
            }
            ActionKind::Attachment(handlers) => {
                let (handler, attachment_type) = (handlers.handler(), handlers.attachment_type());
                let widget_dispatch = invocation
                    .dispatch()
                    .or(registered.default_dispatch())
                    .context(MissingDispatchSnafu { action: invocation.action() })?;
                let id = match widget_dispatch {
                    WidgetDispatch::Attachment(id) => id,
                    other => {
                        let host = Self::resolve_dispatch_target(
                            &window_state.window,
                            other,
                            invocation.action(),
                        )?;
                        window_state
                            .window
                            .newest_live_attachment(host.id(), attachment_type)
                            .context(MissingAttachmentForActionSnafu {
                                action: invocation.action(),
                            })?
                    }
                };

                let dispatched = factory.with_attachment(
                    &mut window_state.window,
                    id,
                    attachment_type,
                    |attachment, widget| handler.call(attachment, widget, payload.as_ref()),
                );
                let Some((result, ops)) = dispatched else {
                    // A key bound to an attachment that an earlier action of the same key took off.
                    tracing::debug!(action = invocation.action().as_str(), "attachment gone");
                    return Ok(());
                };

                queued.extend(ops);
                result.context(WidgetActionSnafu { action: invocation.action() })?;

                Ok(())
            }
        }
    }

    /// Hands `chord` to `action`, which waits for it, surfacing failures to the user.
    fn run_active_claim(
        &mut self,
        window_id: WindowId,
        action: ActionId,
        chord: KeyChord,
        dispatch: &DispatchBus,
    ) -> Result<(), RunnerError> {
        let mut window_state =
            self.windows.remove(&window_id).context(UnknownWindowSnafu { window_id })?;
        let (result, ops) = CtxFactory::new(&self.env, dispatch, &self.windows)
            .feed_claim(&mut window_state.window, chord);
        self.windows.insert(window_id, window_state);
        let applied = self.apply_queued_ops(ops).context(WindowCommandsSnafu);
        self.settle_widgets(window_id);
        let result = result.context(WidgetActionSnafu { action }).and(applied);
        if let Err(err) = &result {
            self.notify_error(with_causes(err));
        }
        result
    }
}
