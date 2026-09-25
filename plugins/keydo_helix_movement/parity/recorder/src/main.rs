//! Records what Helix does for each spec in a corpus directory, as `probe.lua` does for nvim.
//!
//! `helix_recorder <dir>` reads `<dir>/fixture.txt` and `<dir>/specs.json` and writes
//! `<dir>/results.json`. Each spec runs in a fresh `Application` built the way Helix's own
//! integration tests build one: the `integration` feature's test backend, default keymap, LSP off.
//! The start is a 1-wide selection on the spec's `start` character, as Helix's normal-mode cursor.
//!
//! The recorded text area is what the `integration` backend gives (a fixed 120×150 terminal, less
//! the command line and status line), with gutters turned off so every column is text.
//! Positions are 1-based line, 0-based char column.

use std::path::PathBuf;

use anyhow::Context;
use anyhow::Result;
use anyhow::bail;
use crossterm::event::Event;
use crossterm::event::KeyEvent;
use helix_core::Rope;
use helix_core::Selection;
use helix_core::Transaction;
use helix_term::application::Application;
use helix_term::args::Args;
use helix_term::config::Config;
use helix_view::current;
use helix_view::current_ref;
use helix_view::editor::GutterConfig;
use helix_view::editor::LspConfig;
use helix_view::input::parse_macro;
use serde::Deserialize;
use serde::Serialize;
use tokio_stream::wrappers::UnboundedReceiverStream;

/// The Helix release this recorder pins in `Cargo.toml`.
const HELIX: &str = "25.07.1";

#[derive(Deserialize)]
struct Spec {
    id: String,
    /// Helix key notation (`w`, `mi(`, `<C-d>`).
    keys: String,
    start: [usize; 2],
}

#[derive(Serialize)]
struct Results {
    helix: &'static str,
    /// Columns and rows of the view's text area.
    text_area: [u16; 2],
    scrolloff: usize,
    results: Vec<Recorded>,
}

#[derive(Serialize)]
struct Recorded {
    id: String,
    selections: Vec<Range>,
    primary: usize,
    mode: String,
    topline: usize,
    /// The smallest run of lines that differs from the fixture.
    change: LineChange,
}

#[derive(Serialize)]
struct Range {
    anchor: [usize; 2],
    head: [usize; 2],
}

#[derive(Serialize)]
struct LineChange {
    first: usize,
    removed: Vec<String>,
    added: Vec<String>,
}

#[tokio::main(flavor = "multi_thread")]
async fn main() -> Result<()> {
    let dir = PathBuf::from(std::env::args().nth(1).context("usage: helix_recorder <dir>")?);
    let fixture = std::fs::read_to_string(dir.join("fixture.txt"))?;
    let specs: Vec<Spec> = serde_json::from_str(&std::fs::read_to_string(dir.join("specs.json"))?)?;

    let mut results = Vec::new();
    let mut text_area = None;
    for spec in &specs {
        let (recorded, area) =
            record(&fixture, spec).await.with_context(|| format!("spec {}", spec.id))?;
        if text_area.is_some_and(|a| a != area) {
            bail!("spec {} saw a {area:?} text area; earlier specs saw {text_area:?}", spec.id);
        }
        text_area = Some(area);
        results.push(recorded);
    }

    let results = Results {
        helix: HELIX,
        text_area: text_area.unwrap_or_default(),
        scrolloff: config().editor.scrolloff,
        results,
    };
    std::fs::write(dir.join("results.json"), serde_json::to_string_pretty(&results)? + "\n")?;
    Ok(())
}

fn config() -> Config {
    Config {
        editor: helix_view::editor::Config {
            lsp: LspConfig { enable: false, ..Default::default() },
            gutters: GutterConfig { layout: Vec::new(), ..Default::default() },
            // The event loop returns once the editor goes idle; nothing recorded here waits on it.
            idle_timeout: std::time::Duration::from_millis(1),
            ..Default::default()
        },
        keys: helix_term::keymap::default(),
        ..Default::default()
    }
}

async fn record(fixture: &str, spec: &Spec) -> Result<(Recorded, [u16; 2])> {
    let mut app =
        Application::new(Args::default(), config(), helix_core::config::default_lang_loader())?;

    // Replace the scratch buffer with the fixture, cursor on the start character.
    {
        let (view, doc) = current!(app.editor);
        let start = char_idx(&Rope::from_str(fixture), spec.start);
        let whole = (0, doc.text().len_chars(), Some(fixture.into()));
        let transaction = Transaction::change(doc.text(), [whole].into_iter())
            .with_selection(Selection::single(start, start + 1));
        doc.apply(&transaction, view.id);
    }

    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    for key in parse_macro(&spec.keys)? {
        tx.send(Ok(Event::Key(KeyEvent::from(key))))?;
    }
    let mut input = UnboundedReceiverStream::new(rx);
    if !app.event_loop_until_idle(&mut input).await {
        bail!("helix exited");
    }

    let (view, doc) = current_ref!(app.editor);
    let text = doc.text();
    let selection = doc.selection(view.id);
    let area = view.inner_area(doc);
    let recorded = Recorded {
        id: spec.id.clone(),
        selections: selection
            .ranges()
            .iter()
            .map(|r| Range { anchor: position(text, r.anchor), head: position(text, r.head) })
            .collect(),
        primary: selection.primary_index(),
        mode: app.editor.mode.to_string(),
        topline: text.char_to_line(doc.view_offset(view.id).anchor) + 1,
        change: LineChange::between(&lines(&Rope::from_str(fixture)), &lines(text)),
    };

    let errors = app.close().await;
    if let Some(err) = errors.into_iter().next() {
        return Err(err.context("closing helix"));
    }
    Ok((recorded, [area.width, area.height]))
}

fn char_idx(rope: &Rope, [line, col]: [usize; 2]) -> usize {
    rope.line_to_char(line - 1) + col
}

fn position(rope: &Rope, char_idx: usize) -> [usize; 2] {
    let line = rope.char_to_line(char_idx);
    [line + 1, char_idx - rope.line_to_char(line)]
}

/// No line endings, and no empty line after a final newline.
fn lines(rope: &Rope) -> Vec<String> {
    let text = rope.to_string();
    let text = text.strip_suffix('\n').unwrap_or(&text);
    text.split('\n').map(str::to_owned).collect()
}

impl LineChange {
    fn between(before: &[String], after: &[String]) -> Self {
        let mut first = 0;
        while first < before.len() && first < after.len() && before[first] == after[first] {
            first += 1;
        }
        let (mut end_before, mut end_after) = (before.len(), after.len());
        while end_before > first
            && end_after > first
            && before[end_before - 1] == after[end_after - 1]
        {
            end_before -= 1;
            end_after -= 1;
        }
        Self {
            first: first + 1,
            removed: before[first..end_before].to_vec(),
            added: after[first..end_after].to_vec(),
        }
    }
}
