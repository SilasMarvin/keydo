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

use keydo_core::event::KeydoEvent;
use keydo_core::window::WindowId;
use serde_json::Value;

/// How much of a server's prose to keep under the signature. A signature is one line and the
/// documentation under it is a reminder, not the manual.
const MAX_DOC_LINES: usize = 3;

/// A server answered a signature help request.
pub struct SignatureResolved;

impl KeydoEvent for SignatureResolved {
    type Payload = ResolvedSignature;
}

pub struct ResolvedSignature {
    pub window_id: WindowId,
    /// `None` when the cursor is not in a call any more, which is how the panel closes.
    pub signature: Option<Signature>,
}

/// One signature, and where in it the argument being typed sits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signature {
    pub label: String,
    /// Byte indices into `label`, so the three pieces can be sliced straight out of it.
    /// Absent when the server did not say which parameter is active, or named one that is not
    /// in the label it sent.
    pub active: Option<(usize, usize)>,
    pub documentation: Option<String>,
}

/// The signature to show out of a `textDocument/signatureHelp` answer.
///
/// `null` and an empty `signatures` both mean the cursor is not in a call. A server may put
/// `activeParameter` on the signature or on the answer as a whole; the signature's own is the
/// more specific and wins, which is what the spec says and what rust-analyzer relies on when
/// two overloads number their parameters differently.
pub fn from_wire(result: &Value) -> Option<Signature> {
    let signatures = result.get("signatures")?.as_array()?;
    let chosen = result.get("activeSignature").and_then(Value::as_u64).unwrap_or(0) as usize;
    // A server naming a signature it did not send is a server we cannot follow; the first one
    // is the one it would have meant.
    let signature = signatures.get(chosen).or_else(|| signatures.first())?;

    let label = signature.get("label")?.as_str()?.to_string();
    let active_parameter = signature
        .get("activeParameter")
        .and_then(Value::as_u64)
        .or_else(|| result.get("activeParameter").and_then(Value::as_u64))
        .map(|index| index as usize);
    let active = active_parameter
        .and_then(|index| signature.get("parameters")?.as_array()?.get(index).cloned())
        .and_then(|parameter| span_of(&parameter, &label));

    Some(Signature { label, active, documentation: documentation_of(signature) })
}

/// Where a parameter sits in the signature's label, as byte indices.
///
/// `ParameterInformation.label` is either a pair of UTF-16 offsets into the label or the
/// parameter's own text, to be found in it. The offsets are what a server sends once told the
/// client reads them, and the text is what it falls back to; both are in the wild.
fn span_of(parameter: &Value, label: &str) -> Option<(usize, usize)> {
    let value = parameter.get("label")?;
    if let Some(text) = value.as_str() {
        let start = label.find(text)?;
        return Some((start, start + text.len()));
    }
    let offsets = value.as_array()?;
    let start = utf16_to_byte(label, offsets.first()?.as_u64()? as usize)?;
    let end = utf16_to_byte(label, offsets.get(1)?.as_u64()? as usize)?;
    (start <= end).then_some((start, end))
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

/// The prose under a signature, trimmed to a reminder.
fn documentation_of(signature: &Value) -> Option<String> {
    let documentation = signature.get("documentation")?;
    let text =
        documentation.as_str().or_else(|| documentation.get("value")?.as_str())?.trim().to_string();
    if text.is_empty() {
        return None;
    }
    let kept: Vec<&str> = text.lines().take(MAX_DOC_LINES).collect();
    Some(kept.join("\n"))
}

/// The text an edit inserted, when it inserted exactly one run of it.
///
/// A trigger character is a character that was just typed, so a transaction that inserted in
/// several places at once — a multi-cursor edit — is not one of those and says nothing here.
fn typed(changes: &ChangeSet) -> Option<&str> {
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
    /// Two reasons to ask: a character the server named as opening or advancing a call, or a
    /// panel already open — which keeps asking so the highlight follows the comma and so the
    /// panel closes when the call does. The request itself needs a window, because it needs a
    /// cursor, so what happens here is only the decision.
    pub(crate) fn maybe_ask_for_signature(
        &mut self,
        edit: &BufferEdit,
        ctx: &mut dyn ExecutionContext,
    ) {
        let Some(tracked) = self.tracked.get(&edit.buffer_id) else { return };
        let triggered = tracked.servers.iter().any(|attached| {
            self.capabilities.get(attached).is_some_and(|caps| {
                caps.signature_help
                    && typed(&edit.changes).is_some_and(|text| {
                        caps.signature_triggers.iter().any(|t| text.ends_with(t.as_str()))
                    })
            })
        });
        let open = !self.showing_signature.is_empty();
        if !triggered && !open {
            return;
        }
        // Asked of every window showing this buffer: an edit names no window, and the buffer
        // may be on screen in more than one.
        for window_id in self.windows().collect::<Vec<_>>() {
            let shows_it = ctx
                .window(window_id)
                .and_then(|window| window.active_buffer_id())
                .is_some_and(|active| active == edit.buffer_id);
            if shows_it {
                self.ask_signature_help(window_id, edit.buffer_id, ctx);
            }
        }
    }

    /// Puts a signature in the panel of the window that asked, or closes it.
    pub(crate) fn on_signature_resolved(
        &mut self,
        resolved: &ResolvedSignature,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginResult {
        if resolved.signature.is_some() {
            self.showing_signature.insert(resolved.window_id);
        } else {
            self.showing_signature.remove(&resolved.window_id);
        }
        let Some(handle) = self.signature_panels.get(&resolved.window_id).copied() else {
            return Ok(());
        };
        let Some(mut window) = ctx.window(resolved.window_id) else { return Ok(()) };
        let signature = resolved.signature.clone();
        window.with_render(handle, move |panel| panel.show(signature));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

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
        let signature = from_wire(&answer(1)).expect("a signature");

        assert!(signature.label.starts_with("fn compute("));
        let (start, end) = signature.active.expect("an active parameter");
        assert_eq!(&signature.label[start..end], "second: i32");
        assert_eq!(signature.documentation.as_deref(), Some("Adds things up."));
    }

    #[test]
    fn moving_to_the_next_argument_moves_the_span() {
        let first = from_wire(&answer(0)).expect("a signature");
        let third = from_wire(&answer(2)).expect("a signature");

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

        let signature = from_wire(&result).expect("a signature");

        let (start, end) = signature.active.expect("a span");
        assert_eq!(&signature.label[start..end], "b");
    }

    /// The older spelling: the parameter names its own text rather than where it sits.
    #[test]
    fn a_parameter_that_names_itself_is_found_in_the_label() {
        let result = json!({
            "signatures": [{
                "label": "f(alpha, beta)",
                "parameters": [{ "label": "alpha" }, { "label": "beta" }],
            }],
            "activeParameter": 1,
        });

        let signature = from_wire(&result).expect("a signature");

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

        let signature = from_wire(&result).expect("a signature");

        let (start, end) = signature.active.expect("a span");
        assert_eq!(&signature.label[start..end], "n: i32");
    }

    /// The cursor left the call. Nothing to show, which is how the panel closes.
    #[test]
    fn nothing_in_a_call_is_nothing_to_show() {
        assert!(from_wire(&Value::Null).is_none());
        assert!(from_wire(&json!({ "signatures": [] })).is_none());
    }

    /// A server that says nothing about which parameter is active still has a signature worth
    /// showing; it is just shown without anything picked out.
    #[test]
    fn a_signature_with_no_active_parameter_is_still_a_signature() {
        let result = json!({ "signatures": [{ "label": "f(a, b)" }] });

        let signature = from_wire(&result).expect("a signature");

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

        assert_eq!(from_wire(&result).expect("a signature").active, None);
    }

    #[test]
    fn documentation_is_trimmed_to_a_reminder() {
        let result = json!({
            "signatures": [{
                "label": "f()",
                "documentation": "one\ntwo\nthree\nfour\nfive",
            }],
        });

        let signature = from_wire(&result).expect("a signature");

        assert_eq!(signature.documentation.as_deref(), Some("one\ntwo\nthree"));
    }
}

/// The floating panel a signature is shown in.
pub mod panel {
    use keydo_core::plugin::deps::ratatui::buffer::Buffer;
    use keydo_core::plugin::deps::ratatui::layout::Rect;
    use keydo_core::plugin::deps::ratatui::text::Line;
    use keydo_core::plugin::deps::ratatui::text::Span;
    use keydo_core::plugin::deps::ratatui::widgets::Block;
    use keydo_core::plugin::deps::ratatui::widgets::BorderType;
    use keydo_core::plugin::deps::ratatui::widgets::Borders;
    use keydo_core::plugin::deps::ratatui::widgets::Paragraph;
    use keydo_core::plugin::deps::ratatui::widgets::Widget;
    use keydo_core::plugin::deps::ratatui::widgets::Wrap;
    use keydo_core::tui::widget::CurrentWidgetContext;
    use keydo_core::tui::widget::Floatable;
    use keydo_core::tui::widget::Renderable;
    use keydo_core::tui::widget::ViewContext;

    use super::Signature;

    const WIDTH: u16 = 72;
    /// Clear of the status line.
    const BOTTOM_MARGIN: u16 = 1;

    #[derive(Default)]
    pub struct SignaturePanel {
        signature: Option<Signature>,
    }

    impl SignaturePanel {
        pub fn new() -> Self {
            Self::default()
        }

        /// Shows `signature`, or closes if there is none — which is how the server saying
        /// "not in a call any more" reaches the screen.
        pub fn show(&mut self, signature: Option<Signature>) {
            self.signature = signature;
        }

        /// The signature as one line, with the argument being typed picked out.
        fn line(signature: &Signature, ctx: &ViewContext) -> Line<'static> {
            let theme = ctx.runtime().theme();
            let plain = theme.get("ui.notification.text");
            let Some((start, end)) = signature.active else {
                return Line::from(Span::styled(signature.label.clone(), plain));
            };
            let label = &signature.label;
            Line::from(vec![
                Span::styled(label[..start].to_string(), plain),
                Span::styled(label[start..end].to_string(), theme.get("ui.notification.info")),
                Span::styled(label[end..].to_string(), plain),
            ])
        }

        /// What [`render`](Renderable::render) will draw, as plain text, for measuring it.
        fn body(signature: &Signature) -> String {
            match &signature.documentation {
                Some(documentation) => format!("{}\n{documentation}", signature.label),
                None => signature.label.clone(),
            }
        }

        fn height(&self, full: Rect) -> u16 {
            let Some(signature) = &self.signature else {
                return 0;
            };
            let inner = WIDTH.min(full.width).saturating_sub(2);
            if inner == 0 {
                return 0;
            }
            let lines = Paragraph::new(Self::body(signature))
                .wrap(Wrap { trim: false })
                .line_count(inner)
                .max(1) as u16;
            lines.saturating_add(2).min(full.height.saturating_sub(BOTTOM_MARGIN))
        }
    }

    impl Renderable for SignaturePanel {
        fn render(
            &mut self,
            area: Rect,
            buf: &mut Buffer,
            ctx: &ViewContext,
            _current: CurrentWidgetContext,
        ) {
            let Some(signature) = &self.signature else {
                return;
            };
            let theme = ctx.runtime().theme();
            let block = Block::default()
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(theme.get("ui.notification.info"));
            let inner = block.inner(area);
            block.render(area, buf);

            let mut lines = vec![Self::line(signature, ctx)];
            if let Some(documentation) = &signature.documentation {
                for line in documentation.lines() {
                    lines.push(Line::from(Span::styled(
                        line.to_string(),
                        theme.get("ui.notification.text"),
                    )));
                }
            }
            Paragraph::new(lines).wrap(Wrap { trim: false }).render(inner, buf);
        }

        fn as_any(&self) -> &dyn std::any::Any {
            self
        }

        fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
            self
        }
    }

    impl Floatable for SignaturePanel {
        /// Bottom left, where this editor puts what it has to say about the cursor. It shares
        /// that corner with hover, which is not a collision in practice: a hover closes the
        /// moment the cursor moves, and an argument cannot be typed without moving it.
        fn floating_area(&self, full: Rect) -> Rect {
            let height = self.height(full);
            if height == 0 {
                return Rect { x: full.x, y: full.y, width: 0, height: 0 };
            }
            Rect {
                x: full.x,
                y: full.y + full.height.saturating_sub(height + BOTTOM_MARGIN),
                width: full.width.min(WIDTH),
                height,
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn full() -> Rect {
            Rect { x: 0, y: 0, width: 120, height: 40 }
        }

        fn signature() -> Signature {
            Signature {
                label: "fn compute(first: i32, second: i32) -> i32".into(),
                active: Some((11, 21)),
                documentation: None,
            }
        }

        #[test]
        fn an_empty_panel_takes_no_room() {
            assert_eq!(SignaturePanel::new().floating_area(full()).height, 0);
        }

        #[test]
        fn a_signature_sits_above_the_status_line_on_the_left() {
            let mut panel = SignaturePanel::new();
            panel.show(Some(signature()));

            let area = panel.floating_area(full());

            assert_eq!(area.x, 0);
            assert_eq!(area.y + area.height, full().height - BOTTOM_MARGIN);
        }

        /// The server saying the cursor left the call is the panel closing.
        #[test]
        fn showing_nothing_closes_it() {
            let mut panel = SignaturePanel::new();
            panel.show(Some(signature()));
            panel.show(None);

            assert_eq!(panel.floating_area(full()).height, 0);
        }

        #[test]
        fn documentation_makes_the_panel_taller() {
            let mut bare = SignaturePanel::new();
            bare.show(Some(signature()));
            let mut documented = SignaturePanel::new();
            documented.show(Some(Signature {
                documentation: Some("Adds things up.".into()),
                ..signature()
            }));

            assert!(
                documented.floating_area(full()).height > bare.floating_area(full()).height,
                "the prose needs a line of its own"
            );
        }
    }
}

// ── Actions ─────────────────────────────────────────────────────────────────

use keydo_core::buffer::events::BufferEdit;
use keydo_core::context::ExecutionContext;
use keydo_core::plugin::PluginResult;
// The derive expands to `clap::` paths, so the crate has to be nameable here.
use keydo_core::plugin::deps::clap;
use keydo_core::transaction::ChangeSet;
use keydo_core::transaction::Operation;
use serde::Deserialize;
use serde::Serialize;

use crate::LspPlugin;

#[derive(Debug, Clone, clap::Parser, Serialize, Deserialize)]
pub struct BufferArgs {
    /// Which buffer was typed into. A window showing something else declines.
    pub buffer: u64,
}
