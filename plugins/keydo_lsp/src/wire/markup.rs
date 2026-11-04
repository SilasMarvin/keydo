//! The forms a server writes prose in.

use std::borrow::Cow;

use gen_lsp_types::Contents;
use gen_lsp_types::Documentation;
#[allow(deprecated, reason = "servers still answer hovers in `MarkedString`")]
use gen_lsp_types::MarkedString;
use gen_lsp_types::Message;

/// The text of a hover's contents, the deprecated `MarkedString` list joined a line apart.
pub fn hover_text(contents: &Contents) -> Cow<'_, str> {
    match contents {
        Contents::MarkupContent(markup) => Cow::Borrowed(&markup.value),
        Contents::MarkedString(marked) => Cow::Borrowed(marked_text(marked)),
        Contents::MarkedStringList(marked) => {
            Cow::Owned(marked.iter().map(marked_text).collect::<Vec<_>>().join("\n"))
        }
    }
}

/// The text of a `Documentation`.
pub fn documentation_text(documentation: &Documentation) -> &str {
    match documentation {
        Documentation::String(text) => text,
        Documentation::MarkupContent(markup) => &markup.value,
    }
}

/// The text of a diagnostic's message.
pub fn message_text(message: &Message) -> &str {
    match message {
        Message::String(text) => text,
        Message::MarkupContent(markup) => &markup.value,
    }
}

#[allow(deprecated, reason = "servers still answer hovers in `MarkedString`")]
fn marked_text(marked: &MarkedString) -> &str {
    match marked {
        MarkedString::String(text) => text,
        MarkedString::MarkedStringWithLanguage(code) => &code.value,
    }
}
