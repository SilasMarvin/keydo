//! The forms a server writes prose in.

use std::borrow::Cow;

use gen_lsp_types::Contents;
use gen_lsp_types::Documentation;
#[allow(deprecated, reason = "servers still answer hovers in `MarkedString`")]
use gen_lsp_types::MarkedString;
use gen_lsp_types::MarkupContent;
use gen_lsp_types::MarkupKind;
use gen_lsp_types::Message;

/// The markdown of a hover's contents, the deprecated `MarkedString` list joined a blank line
/// apart.
pub fn hover_text(contents: &Contents) -> Cow<'_, str> {
    match contents {
        Contents::MarkupContent(markup) => markup_text(markup),
        Contents::MarkedString(marked) => marked_text(marked),
        Contents::MarkedStringList(marked) => {
            Cow::Owned(marked.iter().map(marked_text).collect::<Vec<_>>().join("\n\n"))
        }
    }
}

/// The markdown of a `Documentation`.
pub fn documentation_text(documentation: &Documentation) -> Cow<'_, str> {
    match documentation {
        Documentation::String(text) => Cow::Owned(plain_as_markdown(text)),
        Documentation::MarkupContent(markup) => markup_text(markup),
    }
}

/// The markdown of `markup`, whatever it was written in.
fn markup_text(markup: &MarkupContent) -> Cow<'_, str> {
    match markup.kind {
        MarkupKind::PlainText => Cow::Owned(plain_as_markdown(&markup.value)),
        MarkupKind::Markdown | MarkupKind::Custom(_) => Cow::Borrowed(&markup.value),
    }
}

/// Plain text as markdown that draws it as written: every line kept, its indent kept, nothing
/// in it read as markup.
fn plain_as_markdown(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let mut markdown = String::with_capacity(text.len() * 2);
    for (at, line) in lines.iter().enumerate() {
        let indent = line.len() - line.trim_start().len();
        // A no-break space, so the indent is drawn rather than read as a code block.
        markdown.extend(std::iter::repeat_n('\u{a0}', indent));
        for ch in line.trim_start().chars() {
            if ch.is_ascii_punctuation() {
                markdown.push('\\');
            }
            markdown.push(ch);
        }
        let next_is_text = lines.get(at + 1).is_some_and(|next| !next.trim().is_empty());
        if !line.trim().is_empty() && next_is_text {
            markdown.push('\\');
        }
        markdown.push('\n');
    }
    markdown
}

/// The text of a diagnostic's message.
pub fn message_text(message: &Message) -> &str {
    match message {
        Message::String(text) => text,
        Message::MarkupContent(markup) => &markup.value,
    }
}

/// A `MarkedString` as markdown: code in its language is fenced as such.
#[allow(deprecated, reason = "servers still answer hovers in `MarkedString`")]
fn marked_text(marked: &MarkedString) -> Cow<'_, str> {
    match marked {
        MarkedString::String(text) => Cow::Borrowed(text),
        MarkedString::MarkedStringWithLanguage(code) => {
            Cow::Owned(format!("```{}\n{}\n```", code.language, code.value))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::markdown;
    use crate::ui::markdown::Styles;

    fn drawn(text: &str) -> Vec<String> {
        markdown::lines(None, &plain_as_markdown(text), None, &Styles::default(), &markdown::plain)
            .lines
            .iter()
            .map(|line| line.spans.iter().map(|span| span.content.as_ref()).collect())
            .collect()
    }

    #[test]
    fn plain_text_is_drawn_as_written() {
        let text = "Returns Vec<String>.\nSee _this_ *and* [that].\n    indented\n\n1. not a list";

        assert_eq!(
            drawn(text),
            [
                "Returns Vec<String>.",
                "See _this_ *and* [that].",
                "\u{a0}\u{a0}\u{a0}\u{a0}indented",
                "",
                "1. not a list",
            ]
        );
    }
}
