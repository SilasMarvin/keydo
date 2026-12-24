use std::error::Error;

/// `err` and each error under it, joined with `": "`. A text with line breaks of its own keeps
/// them.
///
/// Each cause is compared with its parent alone, and left out when the parent's text already
/// shows it: when the parent's text is the cause's (a transparent wrapper), or ends with `": "`
/// and the cause. A cause that only a grandparent shows is kept, so it can repeat. A cause with an
/// empty text is left out too, and the cause under it is compared with the nearest parent that
/// said something.
pub fn with_causes(err: &(dyn Error + 'static)) -> String {
    let mut line = err.to_string();
    let mut parent = line.clone();
    let mut source = err.source();
    while let Some(cause) = source {
        let text = cause.to_string();
        let shown = parent == text || parent.ends_with(&format!(": {text}"));
        if text.is_empty() {
            // An empty cause says nothing, so the one under it is compared with the last that did.
            source = cause.source();
            continue;
        }
        if !shown {
            if !line.is_empty() {
                line.push_str(": ");
            }
            line.push_str(&text);
        }
        parent = text;
        source = cause.source();
    }
    line
}

#[cfg(test)]
mod tests;
