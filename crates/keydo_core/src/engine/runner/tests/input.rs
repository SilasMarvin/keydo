use super::*;

#[tokio::test]
async fn an_action_arriving_mid_count_reads_what_is_pending() {
    let (mut runner, _dispatched) = test_runner();
    let window_id = open_window(&mut runner);
    let key = KeyEvent::from(crossterm::event::KeyCode::Char('3'));
    let window = &mut runner.windows.get_mut(&window_id).expect("open").window;

    let outcomes = window.on_key(
        KeyChord::from_crossterm(&key),
        CrosstermEvent::Key(key),
        &KeymapTrie::default(),
        ModeId::new("test.normal"),
        true,
    );

    assert!(outcomes.is_empty(), "a count alone fires nothing");
    assert_eq!(window.pending_keys().count, NonZeroUsize::new(3), "and stands until it does");
}

#[tokio::test]
async fn keys_that_fired_a_keybind_are_in_effect_until_it_returns() {
    let (mut runner, _dispatched) = test_runner();
    let window_id = open_window(&mut runner);
    let keys = PendingKeysSnapshot::new(Vec::new(), NonZeroUsize::new(3));

    let mut observed = None;
    let outcome: Result<(), ()> = runner.with_keys_in_flight(window_id, keys, |runner| {
        let window_state = runner.windows.remove(&window_id).expect("open");
        observed = Some(window_state.window.pending_keys());
        runner.windows.insert(window_id, window_state);
        Err(())
    });

    assert!(outcome.is_err(), "the invocation failed");
    assert_eq!(observed.expect("it ran").count, NonZeroUsize::new(3), "and saw the count");
    assert!(
        runner.windows.get(&window_id).expect("open").window.pending_keys().is_empty(),
        "which went with it even so"
    );
}

/// The mode a window's editor starts in, taking counts as Helix's does.
struct EditorMode;
impl Mode for EditorMode {
    const ID: &'static str = "core.editor.normal";
    const TITLE: &'static str = "Editor";
    const DESCRIPTION: &'static str = "The mode the editor starts in.";
    const COUNTS: bool = true;
    type Widget = Editor;
}

register_mode!(EditorMode);

/// Counts a hit on the probe.
struct Poke;

impl Action for Poke {
    const ID: &'static str = "test.runner.poke";
    const TITLE: &'static str = "Poke";
    const DESCRIPTION: &'static str = "Counts a hit on the floating probe.";
    const CATEGORY: &'static str = "test";
    type Params = ();
    type Target = WidgetTarget<FloatingProbe>;
}

impl WidgetActionIn<FloatingMode> for Poke {}

/// Claims the next key for the probe.
struct Grab;

impl Action for Grab {
    const ID: &'static str = "test.runner.grab";
    const TITLE: &'static str = "Grab";
    const DESCRIPTION: &'static str = "Claims the next key for the floating probe.";
    const CATEGORY: &'static str = "test";
    type Params = ();
    type Target = WidgetTarget<FloatingProbe>;
}

impl WidgetActionIn<FloatingMode> for Grab {}

fn press(runner: &mut Runner, window_id: WindowId, c: char) {
    let key = KeyEvent::from(crossterm::event::KeyCode::Char(c));
    runner.handle_term(window_id, CrosstermEvent::Key(key)).expect("routed");
}

/// Counts the keys that reach it on the editor it is attached to, and how often it came off.
struct Tally {
    hits: Arc<AtomicUsize>,
    detached: Arc<AtomicUsize>,
}

impl Attachment for Tally {
    const TITLE: &'static str = "Tally";
    type Widget = Editor;

    fn detached(self, _ctx: &mut CtxMut<'_, InWindow>) {
        self.detached.fetch_add(1, Ordering::SeqCst);
    }
}

struct Count;

impl Action for Count {
    const ID: &'static str = "test.runner.count";
    const TITLE: &'static str = "Count";
    const DESCRIPTION: &'static str = "Counts a hit on the tally.";
    const CATEGORY: &'static str = "test";
    type Params = ();
    type Target = AttachmentTarget<Tally>;
}

struct Finish;

impl Action for Finish {
    const ID: &'static str = "test.runner.finish";
    const TITLE: &'static str = "Finish";
    const DESCRIPTION: &'static str = "Detaches the tally.";
    const CATEGORY: &'static str = "test";
    type Params = ();
    type Target = AttachmentTarget<Tally>;
}

const ELSEWHERE_MODE: &str = "test.runner.elsewhere";

/// Another mode for the editor to leave its own for.
struct ElsewhereMode;
impl Mode for ElsewhereMode {
    const ID: &'static str = ELSEWHERE_MODE;
    const TITLE: &'static str = "Elsewhere";
    const DESCRIPTION: &'static str = "A mode for the editor that is not its first.";
    type Widget = Editor;
}

register_mode!(ElsewhereMode);

/// A window whose editor counts each of `editor_keys` into its counter, where a floating
/// probe's `g` pokes it and its `c` claims the next key, and where a tally attached to the
/// editor counts `g` and detaches on `d`.
fn attachment_runner(editor_keys: &[(&str, &Arc<AtomicUsize>)]) -> (Runner, WindowId) {
    let (runner, window_id, _dispatched) = attachment_runner_dispatching(editor_keys);
    (runner, window_id)
}

/// [`attachment_runner`], with the channel its dispatches land on.
fn attachment_runner_dispatching(
    editor_keys: &[(&str, &Arc<AtomicUsize>)],
) -> (Runner, WindowId, mpsc::UnboundedReceiver<EngineMsg>) {
    let (mut runner, dispatched) = test_runner();
    let window_id = open_window(&mut runner);
    let editor = runner.windows.get(&window_id).expect("open").window.focused_widget();

    let mut keymaps = KeymapRegistry::default();
    let layer = keymaps.push_layer(LayerId::new("test"), 0);
    for (keys, counter) in editor_keys {
        layer.push_binding(Binding::new(
            KeyScope::Mode { widget_type: editor.widget_type(), mode: editor.mode() },
            KeySequence::new(keys.chars().map(chord).collect::<Vec<_>>()),
            counting(counter),
        ));
    }
    layer.bind::<FloatingMode>().action::<Poke>().keys("g");
    layer.bind::<FloatingMode>().action::<Grab>().keys("c");
    layer.bind::<Tally>().action::<Count>().keys("g");
    layer.bind::<Tally>().action::<Finish>().keys("d");

    let mut actions = ActionRegistryBuilder::new();
    actions
        .register_widget_action::<Poke>(None, |probe, _, ctx| {
            probe.hits.note_count(ctx);
            probe.hits.poked.fetch_add(1, Ordering::SeqCst);
            Ok(WidgetActionOutcome::done())
        })
        .expect("poke registers");
    actions
        .register_widget_action::<Grab>(None, |_, _, _| {
            Ok(WidgetActionOutcome::read_char(|probe: &mut FloatingProbe, key, ctx| {
                probe.hits.note_count(ctx);
                probe.hits.claimed.fetch_add(1, Ordering::SeqCst);
                anyhow::ensure!(key != '!', "no such key");
                Ok(WidgetActionOutcome::done())
            }))
        })
        .expect("grab registers");
    actions
        .register_attachment_action::<Count>(|tally, _editor, _, _| {
            tally.hits.fetch_add(1, Ordering::SeqCst);
            Ok(AttachmentFlow::Keep)
        })
        .expect("count registers");
    actions
        .register_attachment_action::<Finish>(|_, _, _, _| Ok(AttachmentFlow::Detach))
        .expect("finish registers");
    let actions = actions.finish();
    runner.env = reassembled(&runner.env, keymaps, actions);

    (runner, window_id, dispatched)
}

/// Mounts a probe over the editor the way an LSP reply would, between keys.
fn mount_floating(runner: &mut Runner, window_id: WindowId) -> (WidgetId, Arc<ProbeHits>) {
    let window = &runner.windows.get(&window_id).expect("open").window;
    let anchor = window.focused_widget().typed::<Editor>().expect("an editor");
    let hits = Arc::new(ProbeHits::default());
    let mounted = Arc::new(Mutex::new(None));
    let mount = {
        let (hits, mounted) = (Arc::clone(&hits), Arc::clone(&mounted));
        BindingInvocation::Inline(Arc::new(move |ctx| {
            let probe = FloatingProbe { hits: Arc::clone(&hits) };
            let handle = ctx.attach_floating_focus::<FloatingMode, _>(
                anchor,
                probe,
                200,
                Lifetime::WhileFocusedInMode,
            );
            *mounted.lock().unwrap() = Some(handle.handle().id());
            Ok(())
        }))
    };
    let bus = runner.bus();
    runner.run_keybind(window_id, mount, &bus).expect("the probe mounts");
    let widget_id = mounted.lock().unwrap().expect("mounted");
    (widget_id, hits)
}

#[tokio::test]
async fn a_floating_attachment_takes_its_own_keys_and_leaves_the_rest_to_the_editor() {
    let (gg, k) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let (mut runner, window_id) = attachment_runner(&[("gg", &gg), ("k", &k)]);
    let editor = runner.windows.get(&window_id).expect("open").window.focused_widget();

    press(&mut runner, window_id, 'g');
    let (floating, hits) = mount_floating(&mut runner, window_id);
    let window = &runner.windows.get(&window_id).expect("open").window;
    assert_eq!(window.focused_widget(), editor, "focus stays put");

    press(&mut runner, window_id, 'g');
    assert_eq!(gg.load(Ordering::SeqCst), 1, "a sequence under way finishes as it began");
    assert_eq!(hits.poked.load(Ordering::SeqCst), 0);

    press(&mut runner, window_id, 'g');
    assert_eq!(hits.poked.load(Ordering::SeqCst), 1, "then g is the probe's");
    assert_eq!(gg.load(Ordering::SeqCst), 1);

    press(&mut runner, window_id, 'k');
    assert_eq!(k.load(Ordering::SeqCst), 1, "keys it does not bind are the editor's");

    press(&mut runner, window_id, 'z');
    assert_eq!(hits.raw.load(Ordering::SeqCst), 0, "and it never sees a raw key");

    runner
        .apply_queued_ops(vec![(window_id, WindowOp::RemoveWidget { widget_id: floating })])
        .expect("the probe closes");
    press(&mut runner, window_id, 'g');
    press(&mut runner, window_id, 'g');
    assert_eq!(gg.load(Ordering::SeqCst), 2, "once it closes, g g is the editor's again");
}

#[tokio::test]
async fn a_claim_ends_when_its_floating_attachment_does() {
    let x = Arc::new(AtomicUsize::new(0));
    let (mut runner, window_id) = attachment_runner(&[("x", &x)]);
    let (floating, hits) = mount_floating(&mut runner, window_id);
    press(&mut runner, window_id, 'c');

    runner
        .apply_queued_ops(vec![(window_id, WindowOp::RemoveWidget { widget_id: floating })])
        .expect("the probe closes");
    press(&mut runner, window_id, 'x');

    assert_eq!(hits.claimed.load(Ordering::SeqCst), 0);
    assert_eq!(x.load(Ordering::SeqCst), 1, "the key goes where it would have without the claim");
}

#[tokio::test]
async fn a_key_claimed_by_a_floating_attachment_reaches_it() {
    let (mut runner, window_id) = attachment_runner(&[]);
    let (_, hits) = mount_floating(&mut runner, window_id);

    press(&mut runner, window_id, 'c');
    press(&mut runner, window_id, 'x');

    assert_eq!(hits.claimed.load(Ordering::SeqCst), 1);
    assert_eq!(hits.raw.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn an_action_no_key_fired_has_the_count_typed_so_far_and_not_a_waiting_ones() {
    let (mut runner, window_id) = attachment_runner(&[]);
    let (_, hits) = mount_floating(&mut runner, window_id);
    let bus = runner.bus();
    let window = &runner.windows.get(&window_id).expect("open").window;
    let trie = window.keymap(runner.env.keymaps());
    let [poke, grab] = ['g', 'c'].map(|key| match trie.match_keys(&[chord(key)]) {
        KeymapMatch::Exact { invocation: BindingInvocation::Action(action) } => action.clone(),
        _ => panic!("the probe binds {key}"),
    });

    press(&mut runner, window_id, '3');
    press(&mut runner, window_id, 'c');
    runner.run_sent_action(window_id, &poke, &bus).expect("pokes");
    press(&mut runner, window_id, 'x');
    assert_eq!(*hits.counts.lock().expect("not poisoned"), [0, 3], "the 3 is the waiting one's");

    press(&mut runner, window_id, '4');
    runner.run_sent_action(window_id, &grab, &bus).expect("waits");
    press(&mut runner, window_id, 'x');
    assert_eq!(*hits.counts.lock().expect("not poisoned"), [0, 3, 4]);
}

#[tokio::test]
async fn an_action_that_fails_on_the_key_it_waited_for_tells_the_user_and_ends() {
    let (mut runner, window_id, mut dispatched) = attachment_runner_dispatching(&[]);
    mount_floating(&mut runner, window_id);
    press(&mut runner, window_id, 'c');

    let key = CrosstermEvent::Key(KeyEvent::from(crossterm::event::KeyCode::Char('!')));
    runner.handle_term(window_id, key).expect_err("the action fails");

    let failed = Notification::error("Could not run `test.runner.grab`: no such key");
    assert_eq!(announced::<UserNotification>(&mut dispatched), [failed]);
    let window = &runner.windows.get(&window_id).expect("open").window;
    assert_eq!(window.claiming_action(), None);
}

/// What a tally attached to the editor has seen, and the handle to it.
struct Attached {
    hits: Arc<AtomicUsize>,
    detached: Arc<AtomicUsize>,
    handle: AttachmentHandle<Tally>,
}

impl Attached {
    fn counts(&self) -> (usize, usize) {
        (self.hits.load(Ordering::SeqCst), self.detached.load(Ordering::SeqCst))
    }
}

/// Runs `run` with a context on `window_id` and settles, the way a plugin's reply is handled
/// between keys.
fn between_keys(
    runner: &mut Runner,
    window_id: WindowId,
    run: impl Fn(&mut CtxMut<'_, InWindow>) + Send + Sync + 'static,
) {
    let inline = BindingInvocation::Inline(Arc::new(move |ctx| {
        run(ctx);
        Ok(())
    }));
    let bus = runner.bus();
    runner.run_keybind(window_id, inline, &bus).expect("runs");
    runner.settle_written();
}

fn attach_tally(runner: &mut Runner, window_id: WindowId, lifetime: Lifetime) -> Attached {
    let window = &runner.windows.get(&window_id).expect("open").window;
    let editor = window.focused_widget().typed::<Editor>().expect("an editor");
    let (hits, detached) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let handle = Arc::new(Mutex::new(None));
    {
        let (hits, detached, handle) =
            (Arc::clone(&hits), Arc::clone(&detached), Arc::clone(&handle));
        between_keys(runner, window_id, move |ctx| {
            let tally = Tally { hits: Arc::clone(&hits), detached: Arc::clone(&detached) };
            *handle.lock().unwrap() = Some(ctx.attach(editor, tally, lifetime));
        });
    }
    let handle = handle.lock().unwrap().expect("attached");
    Attached { hits, detached, handle }
}

fn apply_modes(runner: &mut Runner, window_id: WindowId, ops: Vec<WindowOp>) {
    let ops = ops.into_iter().map(|op| (window_id, op)).collect();
    runner.apply_queued_ops(ops).expect("the modes change");
    runner.settle_widgets(window_id);
}

#[tokio::test]
async fn an_attachment_takes_its_own_keys_and_leaves_the_rest_to_its_widget() {
    let (gg, k) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let (mut runner, window_id) = attachment_runner(&[("gg", &gg), ("k", &k)]);

    press(&mut runner, window_id, 'g');
    let tally = attach_tally(&mut runner, window_id, Lifetime::WhileInMode);
    press(&mut runner, window_id, 'g');
    assert_eq!(gg.load(Ordering::SeqCst), 1, "a sequence under way finishes as it began");
    assert_eq!(tally.counts(), (0, 0));

    press(&mut runner, window_id, 'g');
    assert_eq!(tally.counts(), (1, 0), "then g is the attachment's");
    press(&mut runner, window_id, 'k');
    assert_eq!(k.load(Ordering::SeqCst), 1, "keys it does not bind are the editor's");

    press(&mut runner, window_id, 'd');
    assert_eq!(tally.counts(), (1, 1), "detaching runs `detached` once");
    press(&mut runner, window_id, 'g');
    press(&mut runner, window_id, 'g');
    assert_eq!(gg.load(Ordering::SeqCst), 2, "once it detaches, g g is the editor's again");
    assert_eq!(tally.counts(), (1, 1));
}

#[tokio::test]
async fn the_newest_attachment_lies_on_top_whether_it_floats_or_not() {
    let (mut runner, window_id) = attachment_runner(&[]);
    let tally = attach_tally(&mut runner, window_id, Lifetime::WhileInMode);
    let (floating, hits) = mount_floating(&mut runner, window_id);

    press(&mut runner, window_id, 'g');
    assert_eq!(hits.poked.load(Ordering::SeqCst), 1);
    assert_eq!(tally.counts(), (0, 0));

    let newer = attach_tally(&mut runner, window_id, Lifetime::WhileInMode);
    press(&mut runner, window_id, 'g');
    assert_eq!(newer.counts(), (1, 0), "attached after the probe, it lies over the probe");
    assert_eq!(hits.poked.load(Ordering::SeqCst), 1);

    runner
        .apply_queued_ops(vec![(window_id, WindowOp::RemoveWidget { widget_id: floating })])
        .expect("the probe closes");
    press(&mut runner, window_id, 'd');
    press(&mut runner, window_id, 'g');
    assert_eq!(tally.counts(), (1, 0), "and under them both the first is still there");
}

#[tokio::test]
async fn the_newest_attachment_takes_its_keys_until_it_detaches() {
    let (mut runner, window_id) = attachment_runner(&[]);
    let older = attach_tally(&mut runner, window_id, Lifetime::WhileInMode);
    let newer = attach_tally(&mut runner, window_id, Lifetime::WhileInMode);

    press(&mut runner, window_id, 'g');
    assert_eq!((older.counts(), newer.counts()), ((0, 0), (1, 0)));

    press(&mut runner, window_id, 'd');
    press(&mut runner, window_id, 'g');
    assert_eq!((older.counts(), newer.counts()), ((1, 0), (1, 1)));
}

#[tokio::test]
async fn an_attachment_in_a_mode_waits_out_a_pushed_mode_and_comes_off_when_its_mode_is_left() {
    let (mut runner, window_id) = attachment_runner(&[]);
    let tally = attach_tally(&mut runner, window_id, Lifetime::WhileInMode);
    let focus_id = runner.windows.get(&window_id).expect("open").window.main_focus_id();
    let elsewhere = ModeId::new(ELSEWHERE_MODE);

    apply_modes(&mut runner, window_id, vec![WindowOp::PushMode { focus_id, mode: elsewhere }]);
    press(&mut runner, window_id, 'g');
    assert_eq!(tally.counts(), (0, 0), "quiet under a pushed mode");

    apply_modes(&mut runner, window_id, vec![WindowOp::PopMode { focus_id }]);
    press(&mut runner, window_id, 'g');
    assert_eq!(tally.counts(), (1, 0), "live again once it is popped");

    apply_modes(&mut runner, window_id, vec![WindowOp::SetMode { focus_id, mode: elsewhere }]);
    assert_eq!(tally.counts(), (1, 1), "leaving its mode takes it off");
}

#[tokio::test]
async fn an_attachment_until_detached_outlives_its_mode() {
    let (mut runner, window_id) = attachment_runner(&[]);
    let tally = attach_tally(&mut runner, window_id, Lifetime::UntilDetached);
    let focus_id = runner.windows.get(&window_id).expect("open").window.main_focus_id();
    let elsewhere = ModeId::new(ELSEWHERE_MODE);

    apply_modes(&mut runner, window_id, vec![WindowOp::SetMode { focus_id, mode: elsewhere }]);
    press(&mut runner, window_id, 'g');

    assert_eq!(tally.counts(), (1, 0));
}

#[tokio::test]
async fn a_handle_reaches_its_attachment_and_takes_it_off() {
    let (mut runner, window_id) = attachment_runner(&[]);
    let tally = attach_tally(&mut runner, window_id, Lifetime::WhileInMode);
    let handle = tally.handle;

    between_keys(&mut runner, window_id, move |ctx| {
        ctx.with_attachment(handle, |tally| {
            tally.hits.fetch_add(10, Ordering::SeqCst);
        });
    });
    assert_eq!(tally.counts(), (10, 0));

    between_keys(&mut runner, window_id, move |ctx| {
        ctx.detach(handle);
    });
    assert_eq!(tally.counts(), (10, 1));
    let window = &runner.windows.get(&window_id).expect("open").window;
    assert!(window.attachment::<Tally>(handle.id()).is_none());
}

#[tokio::test]
async fn an_attachment_action_run_by_name_reaches_the_focused_widgets_newest() {
    let (mut runner, window_id) = attachment_runner(&[]);
    let older = attach_tally(&mut runner, window_id, Lifetime::WhileInMode);
    let newer = attach_tally(&mut runner, window_id, Lifetime::WhileInMode);

    let count = ActionInvocation::new(
        ActionId::of::<Count>(),
        ParamsSource::Unit,
        Some(WidgetDispatch::Focused),
    );
    let bus = runner.bus();
    runner.run_action_invocation(window_id, &count, &bus).expect("it runs");

    assert_eq!((older.counts(), newer.counts()), ((0, 0), (1, 0)));
}

#[tokio::test]
async fn an_unregistered_action_a_plugin_sends_is_reported_once() {
    let (mut runner, window_id) = attachment_runner(&[]);

    for _ in 0..3 {
        let invocation =
            ActionInvocation::new(ActionId::new("test.unregistered"), ParamsSource::Unit, None);
        let message = DispatchMessage::Action { window_id, invocation };
        let msg = EngineMsg::Dispatch { message };
        runner.handle_message(msg, &mut VecDeque::new(), &mut HashSet::new()).await;
    }

    assert_eq!(runner.unknown_sent, HashSet::from([ActionId::new("test.unregistered")]));
}

#[tokio::test]
async fn an_action_sent_by_type_is_aimed_where_its_registration_says() {
    let (mut runner, window_id) = attachment_runner(&[]);
    let tally = attach_tally(&mut runner, window_id, Lifetime::WhileInMode);

    let count = ActionInvocation::of::<Count>(());
    let bus = runner.bus();
    runner.run_action_invocation(window_id, &count, &bus).expect("it runs");

    assert_eq!(tally.counts(), (1, 0));
}

#[tokio::test]
async fn an_attachment_action_run_by_name_passes_over_a_quieted_one() {
    let (mut runner, window_id) = attachment_runner(&[]);
    let tally = attach_tally(&mut runner, window_id, Lifetime::WhileInMode);
    let focus_id = runner.windows.get(&window_id).expect("open").window.main_focus_id();
    let push = WindowOp::PushMode { focus_id, mode: ModeId::new(ELSEWHERE_MODE) };
    apply_modes(&mut runner, window_id, vec![push]);

    let count = ActionInvocation::new(
        ActionId::of::<Count>(),
        ParamsSource::Unit,
        Some(WidgetDispatch::Focused),
    );
    let bus = runner.bus();
    let ran = runner.run_action_invocation(window_id, &count, &bus);

    assert!(matches!(ran, Err(RunnerError::MissingAttachmentForAction { .. })), "{ran:?}");
    assert_eq!(tally.counts(), (0, 0));
}

#[tokio::test]
async fn a_key_bound_to_an_attachment_already_off_does_nothing() {
    let (mut runner, window_id) = attachment_runner(&[]);
    let tally = attach_tally(&mut runner, window_id, Lifetime::WhileInMode);
    let handle = tally.handle;
    between_keys(&mut runner, window_id, move |ctx| {
        ctx.detach(handle);
    });

    let count = ActionInvocation::new(
        ActionId::of::<Count>(),
        ParamsSource::Unit,
        Some(WidgetDispatch::Attachment(handle.id())),
    );
    let bus = runner.bus();
    runner.run_action_invocation(window_id, &count, &bus).expect("no error to show");

    assert_eq!(tally.counts(), (0, 1));
}

/// Counts, as it settles, the tallies it sees on the editor beside it.
struct Watcher {
    seen: Arc<AtomicUsize>,
}

impl Attachment for Watcher {
    const TITLE: &'static str = "Watcher";
    type Widget = Editor;

    fn settle(&mut self, _: &mut Editor, ctx: &mut CtxMut<'_, Of<Editor>>) -> AttachmentFlow {
        self.seen.store(ctx.attached::<Tally>(ctx.handle()).count(), Ordering::SeqCst);
        AttachmentFlow::Keep
    }
}

#[tokio::test]
async fn an_attachment_settling_sees_the_others_on_its_widget() {
    let (mut runner, window_id) = attachment_runner(&[]);
    let editor = runner.windows.get(&window_id).expect("open").window.focused_widget();
    let editor = editor.typed::<Editor>().expect("an editor");
    let seen = Arc::new(AtomicUsize::new(0));
    {
        let seen = Arc::clone(&seen);
        between_keys(&mut runner, window_id, move |ctx| {
            let watcher = Watcher { seen: Arc::clone(&seen) };
            let lifetime = Lifetime::WhileInMode;
            ctx.attach(editor, watcher, lifetime);
        });
    }

    attach_tally(&mut runner, window_id, Lifetime::WhileInMode);

    assert_eq!(seen.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn an_attachment_action_with_nothing_attached_fails() {
    let (mut runner, window_id) = attachment_runner(&[]);

    let count = ActionInvocation::new(
        ActionId::of::<Count>(),
        ParamsSource::Unit,
        Some(WidgetDispatch::Focused),
    );
    let bus = runner.bus();
    let ran = runner.run_action_invocation(window_id, &count, &bus);

    assert!(matches!(ran, Err(RunnerError::MissingAttachmentForAction { .. })), "{ran:?}");
}

#[tokio::test]
async fn closing_its_window_takes_an_attachment_off() {
    let (mut runner, window_id) = attachment_runner(&[]);
    let tally = attach_tally(&mut runner, window_id, Lifetime::UntilDetached);

    runner.close_window(window_id);

    assert_eq!(tally.counts(), (0, 1));
}
