//! Parity against a recorded Neovim: replay each spec of a corpus through [`Headless`] and compare
//! what keydo does with what nvim did.
//!
//! A corpus is a directory holding `fixture.txt` (the buffer every spec starts from),
//! `specs.json` (what to type) and `results.json` (what nvim did, recorded by `probe.lua`). See
//! this crate's `parity/`.
//!
//! Every spec runs twice from a fresh editor, as it was recorded: once as typed, and once after an
//! operator (`d` unless the spec names another) followed by `<Esc>`.
//!
//! Rules:
//! - The window is the text area nvim recorded with, and the editor must get all of it with the
//!   same scrolloff ([`parity::check_view`]).
//! - A spec whose setup is Ex commands or vim options is [`Status::Unsupported`], not failed: keydo
//!   cannot express that state yet.

// `run` and the adapter have no caller until the plugin exists to adapt.
#![allow(dead_code)]

use std::fs;
use std::path::Path;
use std::path::PathBuf;

use keydo::Keydo;
use keydo::testing::Headless;
use keydo::testing::HeadlessError;
use keydo::testing::keys::parse_vim_keys;
use keydo::testing::parity;
use keydo::testing::parity::LineChange;
use keydo::testing::parity::ParityError;
use keydo::testing::parity::Report;
use keydo::testing::parity::SpecReport;
use keydo::testing::parity::Status;
use keydo::testing::parity::View;
use keydo::testing::parity::compare;
use keydo_core::mode::ModeId;
use keydo_core::selection::Selection;
use keydo_core::tui::widget::editor::Editor;
use ropey::Rope;
use serde::Deserialize;
use snafu::ResultExt;
use snafu::Snafu;

#[derive(Debug, Snafu)]
pub enum CorpusError {
    #[snafu(display("Could not read {}", path.display()))]
    Read { source: std::io::Error, path: PathBuf },

    #[snafu(display("Could not parse {}", path.display()))]
    Parse { source: serde_json::Error, path: PathBuf },

    #[snafu(display("Spec {id} has no recorded result"))]
    Unrecorded { id: String },
}

#[derive(Debug, Clone, Deserialize)]
pub struct Spec {
    pub id: String,
    pub keys: String,
    /// 1-based line, 0-based char column.
    pub start: [usize; 2],
    #[serde(default)]
    pub setup: Vec<String>,
    #[serde(default)]
    pub opts: Vec<String>,
    pub topline: Option<usize>,
    pub op: Option<String>,
    pub op_keys: Option<String>,
    #[serde(default)]
    pub no_op: bool,
    #[serde(default)]
    pub keep_jumps: bool,
}

/// What nvim did, as `probe.lua` recorded it.
#[derive(Debug, Clone, Deserialize)]
pub struct Recorded {
    pub id: String,
    pub end: [usize; 2],
    pub mode_after: String,
    pub visual: Option<[usize; 2]>,
    pub jump: Option<bool>,
    pub topline: usize,
    pub leftcol: [usize; 2],
    pub op_cursor: Option<[usize; 2]>,
    pub op_change: Option<LineChange>,
}

/// `results.json`: what every spec ran under, then what each did.
#[derive(Debug, Deserialize)]
struct Recording {
    nvim: String,
    #[serde(flatten)]
    view: View,
    results: Vec<Recorded>,
}

pub struct Corpus {
    pub fixture: String,
    /// The nvim release that recorded it.
    pub nvim: String,
    pub view: View,
    pub cases: Vec<(Spec, Recorded)>,
}

impl Corpus {
    pub fn load(dir: &Path) -> Result<Self, CorpusError> {
        let fixture = read(&dir.join("fixture.txt"))?;
        let specs: Vec<Spec> = parse(&dir.join("specs.json"))?;
        let Recording { nvim, view, results: recorded } = parse(&dir.join("results.json"))?;
        let cases = specs
            .into_iter()
            .map(|spec| {
                let result = recorded
                    .iter()
                    .find(|r| r.id == spec.id)
                    .cloned()
                    .ok_or_else(|| CorpusError::Unrecorded { id: spec.id.clone() })?;
                Ok((spec, result))
            })
            .collect::<Result<_, CorpusError>>()?;
        Ok(Self { fixture, nvim, view, cases })
    }
}

/// What parity needs from the plugin under test.
pub trait ParityAdapter {
    /// A fresh editor, configured to match the recording's options, scrolloff included.
    fn keydo(&self) -> Keydo;

    /// nvim's `mode(1)` for `mode` (`"n"`, `"i"`, `"v"`, `"V"`, `"\u{16}"`), or `None` if the
    /// plugin's mode has no vim counterpart.
    fn vim_mode(&self, mode: &ModeId) -> Option<String>;

    /// Where vim would say the cursor is, as a char index.
    fn cursor(&self, editor: &Editor) -> usize {
        let text = editor.document.buffer.read();
        editor.document.selection().primary().cursor(text.rope.slice(..))
    }

    /// The other end of a visual selection (vim's `v` mark), as a char index.
    fn visual_start(&self, editor: &Editor) -> usize {
        editor.document.selection().primary().anchor
    }

    /// Whether the last run added a jumplist entry, or `None` if the plugin keeps no jumplist.
    fn jumped(&self, _headless: &Headless) -> Option<bool> {
        None
    }
}

/// Replays every spec of `corpus` against `adapter`'s editor. Fails first if the editor does not
/// get the view nvim recorded with.
pub fn run(corpus: &Corpus, adapter: &dyn ParityAdapter) -> Result<Report, ParityError> {
    parity::check_view(adapter.keydo(), &corpus.fixture, corpus.view)?;
    let specs = corpus
        .cases
        .iter()
        .map(|(spec, recorded)| run_spec(corpus, spec, recorded, adapter))
        .collect::<Result<_, _>>()?;
    Ok(Report { reference: "nvim", specs })
}

fn run_spec(
    corpus: &Corpus,
    spec: &Spec,
    recorded: &Recorded,
    adapter: &dyn ParityAdapter,
) -> Result<SpecReport, ParityError> {
    let report = |status, fields| SpecReport {
        id: spec.id.clone(),
        keys: spec.keys.clone(),
        status,
        fields,
    };
    if let Some(reason) = unsupported(spec) {
        return Ok(report(Status::Unsupported(reason), Vec::new()));
    }

    let drive = |source| ParityError::Drive { source: Box::new(source), id: spec.id.clone() };
    let mut fields = Vec::new();

    let mut headless = stage(corpus, spec, adapter).map_err(drive)?;
    headless.press(&spec.keys).map_err(drive)?;
    let editor = headless.editor().ok_or(HeadlessError::NoEditor).map_err(drive)?;
    let rope = editor.document.buffer.read().rope.clone();
    let mode = adapter.vim_mode(&headless.mode());

    fields.push(compare(
        "cursor",
        Some(recorded.end),
        Some(position(&rope, adapter.cursor(editor))),
    ));
    fields.push(compare("mode", Some(recorded.mode_after.clone()), mode.clone()));
    if let Some(visual) = recorded.visual {
        let actual = mode
            .as_deref()
            .is_some_and(is_visual)
            .then(|| position(&rope, adapter.visual_start(editor)));
        fields.push(compare("visual start", Some(visual), actual));
    }
    let view = &editor.document.state.view_position;
    fields.push(compare(
        "topline",
        Some(recorded.topline),
        Some(rope.char_to_line(view.anchor) + 1),
    ));
    fields.push(compare("leftcol", Some(recorded.leftcol[1]), Some(view.horizontal_offset)));
    if let Some(jump) = recorded.jump {
        fields.push(compare("jump", Some(jump), adapter.jumped(&headless)));
    }

    if let (Some(op_cursor), Some(op_change)) = (recorded.op_cursor, &recorded.op_change) {
        let mut headless = stage(corpus, spec, adapter).map_err(drive)?;
        let op = spec.op.as_deref().unwrap_or("d");
        let keys = spec.op_keys.as_deref().unwrap_or(&spec.keys);
        headless.press(&format!("{op}{keys}<Esc>")).map_err(drive)?;
        let editor = headless.editor().ok_or(HeadlessError::NoEditor).map_err(drive)?;
        let rope = editor.document.buffer.read().rope.clone();
        let change = LineChange::between(&lines(&Rope::from_str(&corpus.fixture)), &lines(&rope));
        fields.push(compare("text after op", Some(op_change.clone()), Some(change)));
        fields.push(compare(
            "cursor after op",
            Some(op_cursor),
            Some(position(&rope, adapter.cursor(editor))),
        ));
    }

    Ok(report(Status::of(&fields), fields))
}

pub fn unsupported(spec: &Spec) -> Option<String> {
    if !spec.setup.is_empty() {
        return Some(format!("setup runs Ex commands: {:?}", spec.setup));
    }
    if !spec.opts.is_empty() {
        return Some(format!("sets vim options: {:?}", spec.opts));
    }
    for keys in [Some(spec.keys.as_str()), spec.op_keys.as_deref()].into_iter().flatten() {
        if let Err(err) = parse_vim_keys(keys) {
            return Some(err.to_string());
        }
    }
    None
}

/// A fresh editor on the fixture, cursor at the spec's start, view at its topline.
fn stage(
    corpus: &Corpus,
    spec: &Spec,
    adapter: &dyn ParityAdapter,
) -> Result<Headless, HeadlessError> {
    let [width, height] = corpus.view.text_area;
    let mut headless = Headless::open(adapter.keydo(), &corpus.fixture, width, height)?;
    let mode = headless.mode();
    let [line, col] = spec.start;
    headless.with_editor_mut(|editor| {
        let rope = editor.document.buffer.read().rope.clone();
        let start = rope.line_to_char(line - 1) + col;
        editor.set_selection(Selection::point(start));
        editor.normalize_selection(&mode);
        if let Some(topline) = spec.topline {
            editor.document.state.view_position.anchor = rope.line_to_char(topline - 1);
        }
    })?;
    Ok(headless)
}

fn is_visual(mode: &str) -> bool {
    matches!(mode.chars().next(), Some('v' | 'V' | '\u{16}'))
}

/// 1-based line, 0-based char column.
fn position(rope: &Rope, char_idx: usize) -> [usize; 2] {
    let line = rope.char_to_line(char_idx);
    [line + 1, char_idx - rope.line_to_char(line)]
}

/// The buffer's lines as nvim lists them: no line endings, and no empty line after a final newline.
pub fn lines(rope: &Rope) -> Vec<String> {
    let text = rope.to_string();
    let text = text.strip_suffix('\n').unwrap_or(&text);
    text.split('\n').map(str::to_owned).collect()
}

fn read(path: &Path) -> Result<String, CorpusError> {
    fs::read_to_string(path).context(ReadSnafu { path })
}

fn parse<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, CorpusError> {
    serde_json::from_str(&read(path)?).context(ParseSnafu { path })
}
