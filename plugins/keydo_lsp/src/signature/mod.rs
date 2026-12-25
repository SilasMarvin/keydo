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
use keydo_core::buffer::events::BufferEdit;
use keydo_core::context::Ctx;
use keydo_core::context::CtxMut;
use keydo_core::context::Global;
use keydo_core::context::InWindow;
use keydo_core::event::Event;
use keydo_core::mode::ModeId;
use keydo_core::transaction::ChangeSet;
use keydo_core::transaction::Operation;
use keydo_core::tui::widget::editor::events::SelectionChange;
use keydo_types::BufferId;
use keydo_types::WindowId;
use serde_json::Value;

use crate::LspPlugin;
use crate::servers::status::ServerKey;
use crate::wire::capabilities::Capabilities;
use crate::wire::capabilities::Feature;
use crate::wire::decode;
use crate::wire::markup::documentation_text;

/// A server answered a signature help request.
pub struct SignatureResolved;

impl Event for SignatureResolved {
    type Payload = ResolvedSignature;
    type Scope = InWindow;
}

pub struct ResolvedSignature {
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
        ctx: &mut CtxMut<'_, Global>,
    ) {
        let Some(mut window) = edit.window.and_then(|window_id| ctx.window_by_id_mut(window_id))
        else {
            return;
        };
        let open = self.signature_open(edit.buffer_id, window.read_only());
        let Some(server) = self.signature_server(edit, open) else { return };
        if window.active_buffer_id() == Some(edit.buffer_id) {
            self.ask_signature_help(edit.buffer_id, edit.typed_in, server, &mut window);
        }
    }

    /// Asks a showing signature's server again when the cursor moves, so it follows or closes.
    pub(crate) fn on_selection_changed(
        &mut self,
        change: &SelectionChange,
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<()> {
        let (window_id, buffer_id) = (ctx.window_id(), change.buffer_id);
        // Typing asks with each key, about the text and cursor as they are now.
        let now =
            ctx.buffers().get(buffer_id).map(|buffer| buffer.read().history().mutation_epoch());
        let cursor = self.selected(buffer_id, ctx.read_only()).map(|at| at.offset);
        if let (Some(now), Some(cursor)) = (now, cursor)
            && self.signature_asked_at.get(&window_id) == Some(&(buffer_id, now, cursor))
        {
            return Ok(());
        }
        let open = self.signature_open(buffer_id, ctx.read_only());
        let showing = self.showing_signature.get(&window_id).filter(|showing| {
            self.tracked.get(&buffer_id).is_some_and(|tracked| tracked.servers.contains(showing))
        });
        let Some(server) = showing.filter(|_| open).cloned() else { return Ok(()) };
        self.ask_signature_help(buffer_id, None, server, ctx);
        Ok(())
    }

    /// Whether this window's signature panel is showing a signature about `buffer_id`.
    fn signature_open(&self, buffer_id: BufferId, ctx: Ctx<'_, InWindow>) -> bool {
        let Some(&handle) = self.signature_panels.get(&ctx.window_id()) else { return false };
        ctx.read(handle).is_some_and(|panel| panel.is_about(buffer_id))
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
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<()> {
        let window_id = ctx.window_id();
        // Looked up first: an answer outliving its window must not put the id back.
        let Some(handle) = self.signature_panels.get(&window_id).copied() else {
            return Ok(());
        };
        if !self.hear_signature(window_id, resolved) {
            return Ok(());
        }
        let (buffer_id, typed_in) = (resolved.buffer_id, resolved.typed_in);
        let language = ctx.buffers().get(buffer_id).and_then(|buffer| {
            let buffer = buffer.read();
            buffer.language().map(|language| language.config.name().to_owned())
        });
        let signature =
            resolved.signature.clone().map(|signature| Signature { language, ..signature });
        ctx.reach(handle, move |panel| panel.show(signature, buffer_id, typed_in));
        Ok(())
    }

    /// Whether `resolved` answers `window_id`'s outstanding question, recording who is showing
    /// the window's signature when it does.
    pub(crate) fn hear_signature(
        &mut self,
        window_id: WindowId,
        resolved: &ResolvedSignature,
    ) -> bool {
        if !self.take_answer(window_id, Feature::SignatureHelp, resolved.asked_id) {
            return false;
        }
        if resolved.signature.is_some() {
            self.showing_signature.insert(window_id, resolved.server.clone());
        } else {
            self.showing_signature.remove(&window_id);
        }
        true
    }
}

#[cfg(test)]
mod tests;

/// The floating panel a signature is shown in.
pub mod panel;
