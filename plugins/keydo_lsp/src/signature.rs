//! The signature of the call the cursor is inside, and which argument is being typed.
//!
//! Nothing asks for this. It appears because a `(` or a `,` was typed, which is the only
//! moment it is useful — you want to know what goes here *while* you are putting something
//! here — and it goes away when the server says the cursor is no longer in a call. The server
//! names the characters that mean "a call is starting"; rust-analyzer's are `(`, `,` and `<`.
//!
//! The answer is a whole signature and the span within it of the argument being typed. The
//! span arrives as a pair of UTF-16 offsets into the label, which is a third coordinate system
//! for one screen's worth of text, so it becomes byte indices as soon as it is read.

use gen_lsp_types::ActiveParameter;
use gen_lsp_types::Documentation;
use gen_lsp_types::ParameterInformation;
use gen_lsp_types::ParameterInformationLabel;
use gen_lsp_types::SignatureHelp;
use keydo_core::buffer::BufferId;
use keydo_core::buffer::events::BufferEdit;
use keydo_core::context::ExecutionContext;
use keydo_core::event::KeydoEvent;
use keydo_core::mode::ModeId;
use keydo_core::plugin::PluginResult;
use keydo_core::transaction::ChangeSet;
use keydo_core::transaction::Operation;
use keydo_core::tui::widget::editor::events::SelectionChange;
use keydo_core::window::WindowId;
use serde_json::Value;

use crate::LspPlugin;
use crate::servers::status::ServerKey;
use crate::wire::capabilities::Capabilities;
use crate::wire::capabilities::Feature;
use crate::wire::decode;
use crate::wire::markup::documentation_text;

/// A server answered a signature help request.
pub struct SignatureResolved;

impl KeydoEvent for SignatureResolved {
    type Payload = ResolvedSignature;
}

pub struct ResolvedSignature {
    pub window_id: WindowId,
    /// The request this answers; anything but the window's outstanding one is ignored.
    pub asked_id: i64,
    /// The server that answered, which the window keeps asking while the panel is up.
    pub server: ServerKey,
    /// The buffer the question was about, which is not always the one on screen by now.
    pub buffer_id: BufferId,
    /// `None` when the cursor is not in a call any more, which is how the panel closes.
    pub signature: Option<Signature>,
    /// The mode the edit that asked was typed in; `None` when the edit was not typed.
    pub typed_in: Option<ModeId>,
}

/// One signature, and where in it the argument being typed sits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signature {
    pub label: String,
    /// Byte indices into `label`, so the three pieces can be sliced straight out of it.
    /// Absent when the server did not say which parameter is active, or named one that is not
    /// in the label it sent.
    pub active: Option<(usize, usize)>,
    /// What it does, as markdown.
    pub documentation: Option<String>,
    /// The language the label is written in, which is the buffer's.
    pub language: Option<String>,
}

/// The signature to show out of a `textDocument/signatureHelp` answer.
///
/// `null` and an empty `signatures` both mean the cursor is not in a call. A server may put
/// `activeParameter` on the signature or on the answer as a whole; the signature's own is the
/// more specific and wins, which is what the spec says and what rust-analyzer relies on when
/// two overloads number their parameters differently.
pub fn from_wire(result: Value) -> Option<Signature> {
    let help: SignatureHelp = decode::read(result)?;
    let chosen = help.active_signature.unwrap_or(0) as usize;
    // A server naming a signature it did not send is a server we cannot follow; the first one
    // is the one it would have meant.
    let chosen = if chosen < help.signatures.len() { chosen } else { 0 };
    let signature = help.signatures.into_iter().nth(chosen)?;

    let active = match signature.active_parameter.or(help.active_parameter) {
        Some(ActiveParameter::Int(index)) => signature
            .parameters
            .as_deref()
            .and_then(|parameters| span_of(parameters, index as usize, &signature.label)),
        Some(ActiveParameter::Null) | None => None,
    };
    let documentation = signature.documentation.as_ref().and_then(documentation_of);
    Some(Signature { label: signature.label, active, documentation, language: None })
}

/// Whether what was just typed ends a call's opening, as this server spells it.
///
/// The text is matched at its end, not anywhere in it: pasting a paragraph that happens to
/// contain a bracket is not someone starting a call.
pub(crate) fn starts_a_call(caps: &Capabilities, text: &str) -> bool {
    caps.signature_help && caps.signature_triggers.iter().any(|t| text.ends_with(t.as_str()))
}

/// Whether an answer asked for in `asked_in` is still about what a window is showing.
pub(crate) fn still_wanted(
    asked_in: (BufferId, ModeId),
    showing: Option<BufferId>,
    mode: ModeId,
) -> bool {
    showing == Some(asked_in.0) && mode == asked_in.1
}

/// Where the parameter at `index` sits in the signature's label, as byte indices.
///
/// Walks the parameters before it because a text label is searched for rather than given:
/// the same text often appears earlier in the label than the parameter does, inside a
/// callback type or an earlier parameter of the same type, and `int, int` spells both of its
/// parameters the same way. Each search starts where the last parameter it could place ended.
fn span_of(
    parameters: &[ParameterInformation],
    index: usize,
    label: &str,
) -> Option<(usize, usize)> {
    // Past the opening bracket, so a return type spelled like a parameter cannot take its
    // place: clangd sends `int max(int, int)` with two labels that are both `int`.
    let mut from = label.find('(').map_or(0, |open| open + 1);
    let mut span = None;
    for parameter in parameters.iter().take(index + 1) {
        // A parameter that cannot be placed does not stop the walk, it just moves nothing on.
        span = placed(&parameter.label, label, from);
        if let Some((_, end)) = span {
            from = end;
        }
    }
    span
}

/// One parameter's span, with a text label searched for from `from` rather than from the
/// start of the label.
///
/// `ParameterInformation.label` is either a pair of UTF-16 offsets into the label or the
/// parameter's own text; the offsets are what a server sends once told the client reads them,
/// and the text is what it falls back to. Both are in the wild.
fn placed(
    parameter: &ParameterInformationLabel,
    label: &str,
    from: usize,
) -> Option<(usize, usize)> {
    match parameter {
        ParameterInformationLabel::String(text) => {
            let start = from + label.get(from..)?.find(text.as_str())?;
            Some((start, start + text.len()))
        }
        ParameterInformationLabel::Tuple((start, end)) => {
            let start = utf16_to_byte(label, *start as usize)?;
            let end = utf16_to_byte(label, *end as usize)?;
            (start <= end).then_some((start, end))
        }
    }
}

/// A UTF-16 offset into `text` as a byte index. `None` when it lands past the end or inside a
/// surrogate pair, either of which means the server and the label disagree about the label.
fn utf16_to_byte(text: &str, offset: usize) -> Option<usize> {
    let mut units = 0;
    for (byte, ch) in text.char_indices() {
        if units == offset {
            return Some(byte);
        }
        units += ch.len_utf16();
    }
    (units == offset).then_some(text.len())
}

/// The prose under a signature, as markdown.
fn documentation_of(documentation: &Documentation) -> Option<String> {
    let text = documentation_text(documentation);
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// The text an edit inserted, when it inserted exactly one run of it.
///
/// A trigger character is a character that was just typed, so a transaction that inserted in
/// several places at once — a multi-cursor edit — is not one of those and says nothing here.
pub(crate) fn typed(changes: &ChangeSet) -> Option<&str> {
    let mut inserts = changes.changes().iter().filter_map(|operation| match operation {
        Operation::Insert(text) => Some(&**text),
        _ => None,
    });
    let first = inserts.next()?;
    inserts.next().is_none().then_some(first)
}

impl LspPlugin {
    /// Asks about the call being typed into, when this edit is the kind that starts one.
    ///
    /// The request itself needs a window, because it needs a cursor, so what happens here is
    /// only the decision.
    pub(crate) fn maybe_ask_for_signature(
        &mut self,
        edit: &BufferEdit,
        ctx: &mut dyn ExecutionContext,
    ) {
        let Some(window_id) = edit.window else { return };
        let open = self.signature_open(window_id, edit.buffer_id, ctx);
        let Some(server) = self.signature_server(edit, open) else { return };
        let shows_it = ctx
            .window(window_id)
            .and_then(|window| window.active_buffer_id())
            .is_some_and(|active| active == edit.buffer_id);
        if shows_it {
            self.ask_signature_help(window_id, edit.buffer_id, edit.typed_in, server, ctx);
        }
    }

    /// Asks a showing signature's server again when the cursor moves, so it follows or closes.
    pub(crate) fn on_selection_changed(
        &mut self,
        change: &SelectionChange,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginResult {
        let (window_id, buffer_id) = (change.window, change.buffer_id);
        // Typing asks with each key, about the text and cursor as they are now.
        let now = ctx.buffers().get(buffer_id).map(|buffer| buffer.read().history.mutation_epoch());
        let cursor = self.selected(window_id, buffer_id, ctx).map(|at| at.offset);
        if let (Some(now), Some(cursor)) = (now, cursor)
            && self.signature_asked_at.get(&window_id) == Some(&(buffer_id, now, cursor))
        {
            return Ok(());
        }
        let open = self.signature_open(window_id, buffer_id, ctx);
        let showing = self.showing_signature.get(&window_id).filter(|showing| {
            self.tracked.get(&buffer_id).is_some_and(|tracked| tracked.servers.contains(showing))
        });
        let Some(server) = showing.filter(|_| open).cloned() else { return Ok(()) };
        self.ask_signature_help(window_id, buffer_id, None, server, ctx);
        Ok(())
    }

    /// Whether `window_id`'s signature panel is showing a signature about `buffer_id`.
    fn signature_open(
        &self,
        window_id: WindowId,
        buffer_id: BufferId,
        ctx: &mut dyn ExecutionContext,
    ) -> bool {
        let Some(&handle) = self.signature_panels.get(&window_id) else { return false };
        ctx.window(window_id)
            .and_then(|window| window.read_render(handle).map(|panel| panel.is_about(buffer_id)))
            .unwrap_or(false)
    }

    /// The server to ask about the call `edit` was typed into, or `None` to ask nothing. `open`
    /// is whether the window's panel is showing a signature for the edited buffer.
    ///
    /// Two reasons to ask: a panel already open, which keeps asking the server that filled it so
    /// the highlight follows the comma and the panel closes when the call does, or a character a
    /// server named as opening or advancing a call. That character goes to the server showing
    /// the panel if it named it too, and otherwise to the first server that did.
    pub(crate) fn signature_server(&self, edit: &BufferEdit, open: bool) -> Option<ServerKey> {
        let window_id = edit.window?;
        let tracked = self.tracked.get(&edit.buffer_id)?;
        // Who filled the panel is only remembered, and outlives it: it counts while the panel
        // is up over a buffer that server still serves.
        let showing = self
            .showing_signature
            .get(&window_id)
            .filter(|showing| open && tracked.servers.contains(showing));
        let Some(text) = edit.typed_in.and_then(|_| typed(&edit.changes)) else {
            return showing.cloned();
        };
        let names = |attached: &&ServerKey| {
            self.capabilities.get(*attached).is_some_and(|caps| starts_a_call(caps, text))
        };
        showing.filter(names).or_else(|| tracked.servers.iter().find(names)).or(showing).cloned()
    }

    /// Puts a signature in the panel of the window that asked, or closes it.
    pub(crate) fn on_signature_resolved(
        &mut self,
        resolved: &ResolvedSignature,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginResult {
        // Looked up first: an answer outliving its window must not put the id back.
        let Some(handle) = self.signature_panels.get(&resolved.window_id).copied() else {
            return Ok(());
        };
        if !self.hear_signature(resolved) {
            return Ok(());
        }
        let (buffer_id, typed_in) = (resolved.buffer_id, resolved.typed_in);
        let language = ctx.buffers().get(buffer_id).and_then(|buffer| {
            let buffer = buffer.read();
            buffer.language.as_ref().map(|language| language.config.name.clone())
        });
        let Some(mut window) = ctx.window(resolved.window_id) else { return Ok(()) };
        let signature =
            resolved.signature.clone().map(|signature| Signature { language, ..signature });
        window.with_render(handle, move |panel| panel.show(signature, buffer_id, typed_in));
        Ok(())
    }

    /// Whether `resolved` answers its window's outstanding question, recording who is showing
    /// the window's signature when it does.
    pub(crate) fn hear_signature(&mut self, resolved: &ResolvedSignature) -> bool {
        if !self.take_answer(resolved.window_id, Feature::SignatureHelp, resolved.asked_id) {
            return false;
        }
        if resolved.signature.is_some() {
            self.showing_signature.insert(resolved.window_id, resolved.server.clone());
        } else {
            self.showing_signature.remove(&resolved.window_id);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use keydo_core::buffer::events::OpenedBuffer;
    use keydo_core::selection::Selection;
    use keydo_core::tui::widget::editor::Editor;
    use keydo_core::window::WindowOpened;
    use serde_json::json;

    use super::*;
    use crate::servers::Notice;
    use crate::servers::Outbound;
    use crate::sync_tests::Serving;
    use crate::tests;

    fn answer(active: u64) -> Value {
        json!({
            "signatures": [{
                "label": "fn compute(first: i32, second: i32, label: &str) -> i32",
                "documentation": { "kind": "markdown", "value": "Adds things up." },
                "parameters": [
                    { "label": [11, 21] },
                    { "label": [23, 34] },
                    { "label": [36, 47] },
                ],
                "activeParameter": active,
            }],
            "activeSignature": 0,
            "activeParameter": active,
        })
    }

    #[test]
    fn the_argument_being_typed_is_the_one_marked() {
        let signature = from_wire(answer(1)).expect("a signature");

        assert!(signature.label.starts_with("fn compute("));
        let (start, end) = signature.active.expect("an active parameter");
        assert_eq!(&signature.label[start..end], "second: i32");
        assert_eq!(signature.documentation.as_deref(), Some("Adds things up."));
    }

    #[test]
    fn moving_to_the_next_argument_moves_the_span() {
        let first = from_wire(answer(0)).expect("a signature");
        let third = from_wire(answer(2)).expect("a signature");

        let (start, end) = first.active.expect("a span");
        assert_eq!(&first.label[start..end], "first: i32");
        let (start, end) = third.active.expect("a span");
        assert_eq!(&third.label[start..end], "label: &str");
    }

    /// The signature's own `activeParameter` is the more specific of the two, which is what
    /// lets two overloads number their parameters differently.
    #[test]
    fn a_signatures_own_active_parameter_beats_the_answers() {
        let result = json!({
            "signatures": [{
                "label": "f(a, b)",
                "parameters": [{ "label": [2, 3] }, { "label": [5, 6] }],
                "activeParameter": 1,
            }],
            "activeParameter": 0,
        });

        let signature = from_wire(result).expect("a signature");

        let (start, end) = signature.active.expect("a span");
        assert_eq!(&signature.label[start..end], "b");
    }

    #[test]
    fn a_signature_saying_no_parameter_is_active_overrides_the_answer() {
        let result = json!({
            "signatures": [{
                "label": "f(a, b)",
                "parameters": [{ "label": [2, 3] }, { "label": [5, 6] }],
                "activeParameter": null,
            }],
            "activeParameter": 1,
        });

        assert_eq!(from_wire(result).expect("a signature").active, None);
    }

    #[test]
    fn the_overload_the_server_chose_is_the_one_shown() {
        let result = json!({
            "signatures": [{ "label": "f(a)" }, { "label": "f(a, b)" }],
            "activeSignature": 1,
        });

        assert_eq!(from_wire(result).expect("a signature").label, "f(a, b)");
    }

    #[test]
    fn a_parameter_the_label_does_not_contain_marks_nothing() {
        // Rather than marking from the start of the label, which is not where it is.
        let result = json!({
            "signatures": [{
                "label": "f(alpha)",
                "parameters": [{ "label": "beta" }],
            }],
            "activeParameter": 0,
        });

        assert_eq!(from_wire(result).expect("a signature").active, None);
    }

    #[test]
    fn an_offset_landing_inside_a_character_marks_nothing() {
        // 🎉 is two UTF-16 units; an offset of 3 is the middle of it, so the server and the
        // label disagree about the label and there is no span to believe.
        let result = json!({
            "signatures": [{
                "label": "f(🎉)",
                "parameters": [{ "label": [3, 4] }],
            }],
            "activeParameter": 0,
        });

        assert_eq!(from_wire(result).expect("a signature").active, None);
    }

    #[test]
    fn a_span_that_ends_before_it_starts_marks_nothing() {
        let result = json!({
            "signatures": [{
                "label": "f(alpha)",
                "parameters": [{ "label": [7, 2] }],
            }],
            "activeParameter": 0,
        });

        assert_eq!(from_wire(result).expect("a signature").active, None, "not a panic");
    }

    #[test]
    fn a_trigger_character_is_recognised_only_at_the_end_of_what_was_typed() {
        let caps = Capabilities {
            signature_help: true,
            signature_triggers: vec!["(".to_string(), ",".to_string()],
            ..Capabilities::default()
        };

        assert!(starts_a_call(&caps, "max("), "an opening bracket starts a call");
        assert!(starts_a_call(&caps, "max(1,"), "so does a comma, for the next argument");
        assert!(!starts_a_call(&caps, "max(1)"), "a closing bracket does not");
        assert!(!starts_a_call(&caps, "see max(1, 2) above"), "nor a bracket in pasted prose");
    }

    #[test]
    fn a_server_that_does_not_offer_signatures_is_not_asked_for_one() {
        let caps = Capabilities {
            signature_help: false,
            signature_triggers: vec!["(".to_string()],
            ..Capabilities::default()
        };

        assert!(!starts_a_call(&caps, "max("), "the trigger list is not an offer to answer");
    }

    #[test]
    fn an_answer_stops_being_wanted_once_the_window_moves_on() {
        let insert = ModeId::new("test.insert");
        let normal = ModeId::new("test.normal");
        let asked_in = (7, insert);

        assert!(still_wanted(asked_in, Some(7), insert), "same buffer, same mode");
        assert!(!still_wanted(asked_in, Some(7), normal), "left the mode it was typed in");
        assert!(!still_wanted(asked_in, Some(8), insert), "the window shows another buffer");
        assert!(!still_wanted(asked_in, None, insert), "the window shows no buffer at all");
    }

    #[test]
    fn two_parameters_spelled_the_same_are_told_apart_by_order() {
        // clangd sends exactly this for `int max(int, int)` when the client cannot read
        // offsets: two labels that are the same text, told apart only by where they sit.
        let result = json!({
            "signatures": [{
                "label": "int max(int, int)",
                "parameters": [{ "label": "int" }, { "label": "int" }],
            }],
            "activeParameter": 1,
        });

        let signature = from_wire(result).expect("a signature");

        let (start, _) = signature.active.expect("a span");
        assert_eq!(start, 13, "the second int, not the first and not the return type");
    }

    #[test]
    fn a_parameter_is_not_found_inside_an_earlier_one() {
        // typescript-language-server always sends text labels, and `a: string` appears in the
        // callback type before it appears as the parameter it names.
        let result = json!({
            "signatures": [{
                "label": "apply(fn: (a: string) => void, a: string)",
                "parameters": [{ "label": "fn: (a: string) => void" }, { "label": "a: string" }],
            }],
            "activeParameter": 1,
        });

        let signature = from_wire(result).expect("a signature");

        let (start, end) = signature.active.expect("a span");
        assert_eq!(start, 31, "the argument, not the one inside the callback type");
        assert_eq!(&signature.label[start..end], "a: string");
    }

    #[test]
    fn a_parameter_that_names_itself_is_found_in_the_label() {
        let result = json!({
            "signatures": [{
                "label": "f(alpha, beta)",
                "parameters": [{ "label": "alpha" }, { "label": "beta" }],
            }],
            "activeParameter": 1,
        });

        let signature = from_wire(result).expect("a signature");

        let (start, end) = signature.active.expect("a span");
        assert_eq!(&signature.label[start..end], "beta");
    }

    /// Offsets are UTF-16, and a label can contain anything the source did.
    #[test]
    fn an_offset_past_a_wide_character_is_read_in_utf16() {
        let result = json!({
            "signatures": [{
                "label": "f(🦀: Crab, n: i32)",
                "parameters": [{ "label": [2, 10] }, { "label": [12, 18] }],
            }],
            "activeParameter": 1,
        });

        let signature = from_wire(result).expect("a signature");

        let (start, end) = signature.active.expect("a span");
        assert_eq!(&signature.label[start..end], "n: i32");
    }

    /// The cursor left the call. Nothing to show, which is how the panel closes.
    #[test]
    fn nothing_in_a_call_is_nothing_to_show() {
        assert!(from_wire(Value::Null).is_none());
        assert!(from_wire(json!({ "signatures": [] })).is_none());
    }

    /// A server that says nothing about which parameter is active still has a signature worth
    /// showing; it is just shown without anything picked out.
    #[test]
    fn a_signature_with_no_active_parameter_is_still_a_signature() {
        let result = json!({ "signatures": [{ "label": "f(a, b)" }] });

        let signature = from_wire(result).expect("a signature");

        assert_eq!(signature.label, "f(a, b)");
        assert_eq!(signature.active, None);
    }

    /// A span the label cannot contain is a server and a client that disagree; showing the
    /// signature with nothing highlighted beats highlighting the wrong thing.
    #[test]
    fn a_span_past_the_end_of_the_label_is_dropped() {
        let result = json!({
            "signatures": [{ "label": "f(a)", "parameters": [{ "label": [2, 99] }] }],
            "activeParameter": 0,
        });

        assert_eq!(from_wire(result).expect("a signature").active, None);
    }

    #[test]
    fn documentation_is_kept_as_markdown_for_the_panel_to_cut() {
        let result = json!({
            "signatures": [{
                "label": "f()",
                "documentation": { "kind": "markdown", "value": "one\n\n`two`\n\nthree\n" },
            }],
        });

        let signature = from_wire(result).expect("a signature");

        assert_eq!(signature.documentation.as_deref(), Some("one\n\n`two`\n\nthree"));
    }

    /// A stage over `text` at `at`, its server offering signature help, showing one if `shown`.
    fn signing(text: &str, at: usize, shown: bool) -> Serving {
        let mut serving = Serving::new(text);
        let caps = Capabilities { signature_help: true, ..Capabilities::default() };
        serving.plugged.plugin().capabilities.insert(serving.server.clone(), caps);
        let window_id = serving.stage.window().id;
        serving.deliver::<OpenedBuffer>(serving.buffer_id());
        serving.deliver::<WindowOpened>(window_id);
        move_to(&mut serving, at);
        if shown {
            let handle = serving.plugged.plugin().signature_panels[&window_id];
            let (buffer_id, signature) = (serving.buffer_id(), from_wire(answer(0)));
            serving.stage.handle(|ctx| {
                let mut window = ctx.current_window().expect("a window");
                let mode = window.focused_widget().mode;
                window
                    .with_render(handle, move |panel| panel.show(signature, buffer_id, Some(mode)));
            });
            let server = serving.server.clone();
            serving.plugged.plugin().showing_signature.insert(window_id, server);
        }
        let _opened = tests::sent(&mut serving.received);
        serving
    }

    /// Moves the editor's cursor to `at`, and hands the plugin what that fired.
    fn move_to(serving: &mut Serving, at: usize) {
        serving.stage.handle(|ctx| {
            let mut window = ctx.current_window().expect("a window");
            let editor = window.focused_widget().typed::<Editor>().expect("the editor").handle;
            window.with_focus(editor, move |editor| editor.set_selection(Selection::point(at)));
        });
        serving.pump();
    }

    fn asks_for_signatures(outbound: &Outbound) -> bool {
        match outbound {
            Outbound::Request { method, .. } => *method == "textDocument/signatureHelp",
            _ => false,
        }
    }

    fn signature_questions(serving: &mut Serving) -> usize {
        tests::sent(&mut serving.received).iter().filter(|it| asks_for_signatures(it)).count()
    }

    #[tokio::test]
    async fn moving_the_cursor_while_a_signature_shows_asks_the_server_again() {
        let mut serving = signing("fn main() {\n    compute(1, 2);\n}\n", 24, true);

        move_to(&mut serving, 25);

        assert_eq!(signature_questions(&mut serving), 1);
    }

    #[tokio::test]
    async fn moving_the_cursor_with_no_signature_showing_asks_nothing() {
        let mut serving = signing("fn main() {\n    compute(1, 2);\n}\n", 24, false);

        move_to(&mut serving, 25);

        assert_eq!(signature_questions(&mut serving), 0);
    }

    #[tokio::test]
    async fn two_keys_handled_in_one_batch_ask_once_each_about_the_text_the_server_has() {
        let mut serving = signing("fn main() {\n    compute(1, );\n}\n", 27, true);

        serving.stage.type_text("2");
        serving.stage.type_text("3");
        serving.pump();

        let sent = tests::sent(&mut serving.received);
        let asked: Vec<usize> =
            (0..sent.len()).filter(|at| asks_for_signatures(&sent[*at])).collect();
        let changed =
            sent.iter().rposition(|it| matches!(it, Outbound::Notice(Notice::DidChange { .. })));
        assert_eq!(asked.len(), 2, "one question per key, none for the moves they made");
        let last = asked.last().copied();
        assert!(changed.is_some_and(|changed| last > Some(changed)), "the one that stands, after");
    }

    #[tokio::test]
    async fn a_key_typed_in_a_call_asks_once_and_after_the_server_has_the_key() {
        let mut serving = signing("fn main() {\n    compute(1, );\n}\n", 27, true);

        serving.stage.type_text("2");
        serving.pump();

        let sent = tests::sent(&mut serving.received);
        let asked: Vec<usize> =
            (0..sent.len()).filter(|at| asks_for_signatures(&sent[*at])).collect();
        let changed =
            sent.iter().position(|it| matches!(it, Outbound::Notice(Notice::DidChange { .. })));
        assert_eq!(asked.len(), 1, "one question for the key and the move it made");
        assert!(changed.is_some_and(|changed| changed < asked[0]), "asked about text it holds");
    }
}

/// The floating panel a signature is shown in.
pub mod panel {
    use keydo_core::buffer::BufferId;
    use keydo_core::context::ExecutionContext;
    use keydo_core::mode::ModeId;
    use keydo_core::plugin::deps::ratatui::buffer::Buffer;
    use keydo_core::plugin::deps::ratatui::layout::Position;
    use keydo_core::plugin::deps::ratatui::layout::Rect;
    use keydo_core::plugin::deps::ratatui::layout::Size;
    use keydo_core::plugin::deps::ratatui::style::Modifier;
    use keydo_core::plugin::deps::ratatui::style::Style;
    use keydo_core::plugin::deps::ratatui::text::Line;
    use keydo_core::plugin::deps::ratatui::text::Span;
    use keydo_core::tui::markdown::CodeHighlighter;
    use keydo_core::tui::markdown::FenceHighlighter;
    use keydo_core::tui::markdown::Header;
    use keydo_core::tui::popup::MarkdownPanel;
    use keydo_core::tui::popup::PopupFrame;
    use keydo_core::tui::popup::Side;
    use keydo_core::tui::widget::CurrentWidgetContext;
    use keydo_core::tui::widget::FloatSpace;
    use keydo_core::tui::widget::Floatable;
    use keydo_core::tui::widget::Renderable;
    use keydo_core::tui::widget::ViewContext;
    use keydo_core::tui::widget::editor::Editor;

    use super::Signature;

    const WIDTH: u16 = 72;
    /// Rows of documentation under the signature: a reminder, not the manual.
    const DOC_ROWS: u16 = 3;

    #[derive(Default)]
    pub struct SignaturePanel {
        signature: Option<Signature>,
        /// The buffer and mode the answer was asked in, so [`Self::settle`] can tell when it
        /// stopped being about what is on screen.
        asked_in: Option<(BufferId, ModeId)>,
        /// The label shown and where in the text the cursor was when it first showed, so typing
        /// the arguments along the line does not slide it along.
        anchor: Option<(String, usize)>,
    }

    impl SignaturePanel {
        pub fn new() -> Self {
            Self::default()
        }

        /// Whether a signature asked about `buffer_id` is showing.
        pub fn is_about(&self, buffer_id: BufferId) -> bool {
            self.signature.is_some() && self.asked_in.is_some_and(|(asked, _)| asked == buffer_id)
        }

        /// Shows `signature`, or closes if there is none — which is how the server saying
        /// "not in a call any more" reaches the screen.
        ///
        /// An answer to an edit that was not typed keeps the mode already recorded, and opens
        /// nothing when there is none.
        pub fn show(
            &mut self,
            signature: Option<Signature>,
            buffer_id: BufferId,
            typed_in: Option<ModeId>,
        ) {
            let mode = typed_in.or(self.asked_in.map(|(_, mode)| mode));
            self.asked_in = mode.filter(|_| signature.is_some()).map(|mode| (buffer_id, mode));
            self.signature = signature.filter(|_| self.asked_in.is_some());
        }

        /// The signature over its documentation.
        fn docs(signature: &Signature) -> MarkdownPanel<'_> {
            let language = signature.language.as_deref();
            let header = Header::Code { code: signature.label.trim(), language };
            MarkdownPanel::new(header, signature.documentation.as_deref().unwrap_or_default())
        }

        /// Holds on to where in the text the signature first showed, until its label changes or
        /// the cursor leaves that row.
        fn settle_anchor(&mut self, ctx: &mut dyn ExecutionContext) {
            let Some(label) = self.signature.as_ref().map(|signature| signature.label.as_str())
            else {
                self.anchor = None;
                return;
            };
            let cursor = ctx.view().and_then(|view| {
                let window = view.window();
                let main = window.main_widget();
                let area = window.area_of(main.id.widget_id())?;
                let editor = window.main_ref::<Editor>()?;
                let laid = editor.document.laid(area, Some(main.mode), &view);
                let cursor = editor.document.selection().primary().cursor(laid.text());
                let row = |char_idx| laid.cell_of(char_idx).map(|cell| cell.y);
                let held = self.anchor.as_ref().is_some_and(|(held, at)| {
                    held == label && row(*at).is_some_and(|at| Some(at) == row(cursor))
                });
                Some((cursor, held))
            });
            match cursor {
                Some((_, true)) => {}
                Some((cursor, false)) => self.anchor = Some((label.to_string(), cursor)),
                None => self.anchor = None,
            }
        }

        /// The cell the text it holds on to is drawn in.
        fn anchored(&self, space: FloatSpace<'_>, ctx: &ViewContext) -> Option<Position> {
            let (_, at) = self.anchor.as_ref()?;
            let window = ctx.window();
            let editor = window.main_ref::<Editor>()?;
            let mode = Some(window.main_widget().mode);
            editor.document.laid(space.main, mode, ctx).cell_of(*at)
        }

        /// Over the line being typed, its text from where the signature first showed on that row.
        fn area(&self, space: FloatSpace<'_>, anchored: Option<Position>) -> Rect {
            let Some(docs) =
                self.signature.as_ref().map(Self::docs).filter(|docs| !docs.is_empty())
            else {
                return Rect::default();
            };
            let cursor = space.cursor.get();
            let text =
                cursor.map(|cursor| anchored.filter(|at| at.y == cursor.y).unwrap_or(cursor));
            let width = docs.wanted_width().min(WIDTH).min(space.main.width);
            let height = docs
                .header_rows(width)
                .saturating_add(DOC_ROWS)
                .saturating_add(PopupFrame::CHROME.height);
            docs.beside(&space, text, Size { width: WIDTH, height }, Side::Above)
        }
    }

    /// `lines` with the bytes `start..end` of the text they spell, a line apart, drawn in `style`
    /// too.
    fn picked_out(
        lines: Vec<Line<'static>>,
        (start, end): (usize, usize),
        style: Style,
    ) -> Vec<Line<'static>> {
        let mut at = 0;
        let mut picked = Vec::new();
        for line in lines {
            let mut spans = Vec::new();
            for span in line.spans {
                let (from, to) = (at, at + span.content.len());
                at = to;
                let (low, high) = (start.clamp(from, to) - from, end.clamp(from, to) - from);
                let text = span.content.as_ref();
                for (part, stands_out) in
                    [(&text[..low], false), (&text[low..high], true), (&text[high..], false)]
                {
                    if !part.is_empty() {
                        let style = if stands_out { span.style.patch(style) } else { span.style };
                        spans.push(Span::styled(part.to_string(), style));
                    }
                }
            }
            at += 1;
            picked.push(Line::from(spans));
        }
        picked
    }

    impl Renderable for SignaturePanel {
        /// Closes itself once the window has left the buffer or the mode it was asked in.
        fn settle(&mut self, ctx: &mut dyn ExecutionContext, _current: CurrentWidgetContext) {
            if let Some((buffer_id, mode)) = self.asked_in {
                let wanted = ctx.current_window().is_none_or(|window| {
                    let (buffer, focused) = (window.active_buffer_id(), window.focused_widget());
                    super::still_wanted((buffer_id, mode), buffer, focused.mode)
                });
                if !wanted {
                    self.show(None, buffer_id, None);
                }
            }
            self.settle_anchor(ctx);
        }

        fn render(
            &self,
            area: Rect,
            buf: &mut Buffer,
            ctx: &ViewContext,
            _current: CurrentWidgetContext,
        ) {
            let Some(signature) = &self.signature else {
                return;
            };
            let docs = Self::docs(signature);
            let theme = ctx.runtime().theme();
            let base = FenceHighlighter::new(ctx.runtime().syntax_loader(), theme);
            let stands_out = theme.try_get_exact("ui.popup.active").unwrap_or_else(|| {
                Style::new().add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
            });
            let label = signature.label.trim();
            // Offsets into the label, which the header holds trimmed.
            let lead = signature.label.len() - signature.label.trim_start().len();
            let active = signature
                .active
                .map(|(start, end)| (start.saturating_sub(lead), end.saturating_sub(lead)));
            let highlight = |language: Option<&str>, code: &str| {
                if code != label {
                    return base.highlight(language, code);
                }
                let lines = base.highlight(language, code).unwrap_or_else(|| {
                    code.lines().map(|line| Line::raw(line.to_string())).collect()
                });
                Some(match active {
                    Some(active) => picked_out(lines, active, stands_out),
                    None => lines,
                })
            };
            docs.render(area, buf, theme, &highlight, None);
        }

        fn as_any(&self) -> &dyn std::any::Any {
            self
        }

        fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
            self
        }
    }

    impl Floatable for SignaturePanel {
        fn place(
            &self,
            space: FloatSpace<'_>,
            ctx: &ViewContext,
            _: CurrentWidgetContext,
        ) -> Option<Rect> {
            Some(self.area(space, self.anchored(space, ctx)))
        }
    }

    #[cfg(test)]
    mod tests {
        use std::sync::Arc;

        use keydo_core::buffer::core::Buffer as TextBuffer;
        use keydo_core::config::EditorConfig;
        use keydo_core::selection::Selection;
        use keydo_core::test::runtime;
        use keydo_core::test::runtime::NoopDispatchSink;
        use keydo_core::test::runtime::Stage;
        use keydo_core::tui::widget::FloatCursor;
        use keydo_core::window::RenderHandle;
        use ropey::Rope;

        use super::*;

        fn full() -> Rect {
            Rect { x: 0, y: 0, width: 120, height: 40 }
        }

        #[test]
        fn a_panel_sits_over_the_line_being_typed() {
            let mut panel = SignaturePanel::new();
            panel.show(Some(signature()), 1, Some(ModeId::new("test.insert")));

            let area = panel.area(
                FloatSpace {
                    cursor: FloatCursor::at(Some(Position::new(8, 20))),
                    ..FloatSpace::bare(full())
                },
                None,
            );

            let x = 8 - PopupFrame::BORDER - PopupFrame::PADDING;
            assert_eq!((area.x, area.y + area.height), (x, 20));
        }

        fn at(x: u16, y: u16) -> FloatSpace<'static> {
            FloatSpace {
                cursor: FloatCursor::at(Some(Position::new(x, y))),
                ..FloatSpace::bare(full())
            }
        }

        #[test]
        fn typing_the_arguments_leaves_it_where_it_opened() {
            let mut panel = SignaturePanel::new();
            panel.show(Some(signature()), 1, Some(ModeId::new("test.insert")));
            let opened = panel.area(at(8, 20), None);

            assert_eq!(panel.area(at(15, 20), Some(Position::new(8, 20))).x, opened.x);
        }

        #[test]
        fn arguments_continued_on_another_row_take_it_along() {
            let mut panel = SignaturePanel::new();
            panel.show(Some(signature()), 1, Some(ModeId::new("test.insert")));
            let moved = panel.area(at(4, 21), Some(Position::new(8, 20)));

            assert_eq!(
                (moved.x, moved.bottom()),
                (4 - PopupFrame::BORDER - PopupFrame::PADDING, 21)
            );
        }

        /// An editor on `text` with its cursor at `cursor`, the panel over it showing a signature.
        fn staged(text: &str, cursor: usize) -> Stage {
            let (mut stage, panel) = mounted(text, cursor);
            show(&mut stage, panel, Some(signature()));
            stage
        }

        fn show(stage: &mut Stage, panel: RenderHandle<SignaturePanel>, shown: Option<Signature>) {
            let (buffer_id, mode) = (stage.buffer().id(), stage.window().focused_widget().mode);
            stage.handle(|ctx| {
                let mut window = ctx.current_window().expect("a window");
                window.with_render(panel, move |panel| panel.show(shown, buffer_id, Some(mode)));
            });
        }

        /// An editor on `text` with its cursor at `cursor`, and an empty panel over it.
        fn mounted(text: &str, cursor: usize) -> (Stage, RenderHandle<SignaturePanel>) {
            let buffer = TextBuffer::builder().from_rope("signature", Rope::from_str(text)).build();
            let env = runtime::env(EditorConfig::default());
            let mut stage = Stage::new(env, buffer.expect("buffer"), Arc::new(NoopDispatchSink));
            stage.act(|editor: &mut Editor, _, _| editor.set_selection(Selection::point(cursor)));
            let panel = stage.handle(|ctx| {
                let mut window = ctx.current_window().expect("a window");
                window.add_floating_render_only(SignaturePanel::new(), 10)
            });
            (stage, panel)
        }

        /// The column the signature's text starts in.
        fn label_column(stage: &mut Stage) -> usize {
            let rows = stage.draw();
            let row = rows.iter().find(|row| row.contains("fn compute")).expect("the panel");
            row.chars().count() - row.split("fn compute").last().expect("its text").chars().count()
        }

        #[test]
        fn the_panel_stays_where_it_opened_while_the_arguments_are_typed() {
            let mut stage = staged("\n\n\n\nlet total = compute();\n", 24);
            let opened = label_column(&mut stage);

            stage.type_text("1, 2");

            assert_eq!(label_column(&mut stage), opened);
        }

        #[test]
        fn a_panel_shown_again_after_it_closed_opens_where_the_cursor_is() {
            let (mut stage, panel) = mounted("\n\n\n\nlet total = compute();\n", 24);
            show(&mut stage, panel, Some(signature()));
            let opened = label_column(&mut stage);

            show(&mut stage, panel, None);
            stage.type_text("1, 2");
            show(&mut stage, panel, Some(signature()));

            assert_eq!(label_column(&mut stage), opened + 4);
        }

        #[test]
        fn the_panel_follows_arguments_continued_on_another_line() {
            let mut stage = staged("\n\n\n\nlet total = compute();\n", 24);
            let opened = label_column(&mut stage);

            stage.type_text("\n1");

            assert!(label_column(&mut stage) < opened, "at the cursor's column on its new line");
        }

        fn signature() -> Signature {
            Signature {
                label: "fn compute(first: i32, second: i32) -> i32".into(),
                active: Some((11, 21)),
                documentation: None,
                language: None,
            }
        }

        #[test]
        fn an_empty_panel_takes_no_room() {
            assert_eq!(SignaturePanel::new().area(FloatSpace::bare(full()), None).height, 0);
        }

        #[test]
        fn a_signature_sits_above_the_status_line_on_the_left() {
            let mut panel = SignaturePanel::new();
            panel.show(Some(signature()), 1, Some(ModeId::new("test.insert")));

            let area = panel.area(FloatSpace::bare(full()), None);

            assert_eq!(area.x, 0);
            assert_eq!(area.y + area.height, full().height);
        }

        /// The server saying the cursor left the call is the panel closing.
        #[test]
        fn showing_nothing_closes_it() {
            let mut panel = SignaturePanel::new();
            panel.show(Some(signature()), 1, Some(ModeId::new("test.insert")));
            panel.show(None, 1, Some(ModeId::new("test.insert")));

            assert_eq!(panel.area(FloatSpace::bare(full()), None).height, 0);
        }

        #[test]
        fn documentation_makes_the_panel_taller() {
            let mut bare = SignaturePanel::new();
            bare.show(Some(signature()), 1, Some(ModeId::new("test.insert")));
            let mut documented = SignaturePanel::new();
            documented.show(
                Some(Signature { documentation: Some("Adds things up.".into()), ..signature() }),
                1,
                Some(ModeId::new("test.insert")),
            );

            assert!(
                documented.area(FloatSpace::bare(full()), None).height
                    > bare.area(FloatSpace::bare(full()), None).height,
                "the prose needs a line of its own"
            );
        }

        #[test]
        fn the_mode_recorded_is_the_one_typed_in() {
            let mut panel = SignaturePanel::new();
            panel.show(Some(signature()), 1, Some(ModeId::new("test.other")));
            panel.show(Some(signature()), 1, Some(ModeId::new("test.insert")));

            assert_eq!(panel.asked_in, Some((1, ModeId::new("test.insert"))));
        }

        #[test]
        fn an_answer_to_an_untyped_edit_keeps_the_mode_already_recorded() {
            let mut panel = SignaturePanel::new();
            panel.show(Some(signature()), 1, Some(ModeId::new("test.insert")));
            panel.show(Some(signature()), 1, None);

            assert_eq!(panel.asked_in, Some((1, ModeId::new("test.insert"))));
            assert!(panel.area(FloatSpace::bare(full()), None).height > 0);
        }

        #[test]
        fn an_answer_to_an_untyped_edit_opens_nothing_on_its_own() {
            let mut panel = SignaturePanel::new();
            panel.show(Some(signature()), 1, None);

            assert_eq!(panel.asked_in, None);
            assert_eq!(panel.area(FloatSpace::bare(full()), None).height, 0);
        }
    }
}
