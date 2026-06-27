# Buffer search plugin (`keydo_buffer_search`)

> **Status (2026-06-23): Phases 1–3 implemented (minus dot-repeat).**
> - Phase 1: `/` `?` `n` `N` + select-mode extend, incremental preview, Enter/Esc,
>   per-buffer last-search.
> - Phase 2: `s` select-regex, `S` split, `K`/`A-K` keep/remove — reusing the
>   prompt in transform modes, previewing live from the original selection (the
>   transforms `select_on_matches`/`split_on_matches`/`keep_or_remove_matches`
>   already existed in core `selection.rs`).
> - Phase 3: `Alt-/` select-all-matches-in-buffer (headline one-key), `*`/`A-*`
>   search-current-selection (escaped, `\b`-wrapped / plain).
> - **Deferred:** `AddNextOccurrence` (Cmd-D) and `gn` operate-on-next — both need
>   word-under-cursor and/or dot-repeat infra not yet built. Phase 4 (highlight-all
>   live preview) still gated on the decoration pipeline.
>
> The cross-widget mechanism is **reach (`WindowOps::with_focus`), not action
> dispatch**. Where the prose below says "dispatch a `SearchPreview` action with
> `WidgetDispatch::Main`", read instead: the prompt widget computes the result
> itself (it has buffer read access) and applies it via
> `with_focus(editor_handle, |e| e.document.selection = …)` — reach as a pure
> setter. Dock priority is **101** (above the status line's 100), not 90. Where
> the prose below parks last-search in the **Window** `Extensible` bag (§6), read
> the **buffer** bag instead — search state follows the document, not the window.

Helix/Neovim-style in-buffer `/` search, built as a replaceable plugin. Native
multi-cursor is the whole point: search is not just navigation, it's the primary
way to fan a selection out into many cursors. We mirror Helix's selection-first
model and out-polish it on the two things Helix never shipped (one-key
select-all-matches, dot-repeatable operate-on-next).

## 0. The load-bearing insight: matches *are* selections

This editor is selection-first (`editor.document.selection: Selection`, a list of
`Range`s), and selections already render highlighted via the normal render path.
So a "search match" needs **no new rendering** — it's a `Range` we drop into the
selection. Everything Helix's search does is a transform on `Selection`:

- `/` next match → replace primary range with the match range.
- select-mode `n` → push the match range as an additional cursor.
- `s` select_regex → one range per match inside each current range.
- "select all matches in buffer" → set selection to every match in the rope.

The committed/active state is therefore free today. The **only** thing that needs
infrastructure we don't have is a *dimmed live preview of the not-yet-selected
matches while typing* — that needs the decoration pipeline (§7), is a should-have,
and Helix itself doesn't do it. We scope it to a later phase and ship the core
without it.

## 1. What we're matching (verified against current Helix)

Corrections to common assumptions, confirmed against Helix `master`:

- `*` is the **word-boundary** variant (`search_selection_detect_word_boundaries`,
  wraps the escaped selection in `\b`); `A-*` is the **plain** one
  (`search_selection`). This is the reverse of the old behavior — don't swap them.
- Normal-mode `n`/`N` (`search_next`/`search_prev`) **replace** the primary. The
  *extend* behavior is separate commands (`extend_search_next`/`_prev`) bound only
  in select mode. There is no `A-n` search binding.
- Helix uses `regex-cursor` (since 25.01), same flavor as the `regex` crate:
  linear-time, **no backreferences, no lookaround**, full Unicode, inline flags
  `(?i)(?m)(?s)(?x)`. Smart-case default on; wrap-around default on.
- Escape restores **both** the original selection and the original view offset.
- No single-key "select all matches" exists in Helix — it's the `%` then
  `s<regex><ret>` chord. We make it one command (headline feature).

## 2. Everything needed already exists in-tree

| Need | Where it already lives |
|------|------------------------|
| Rope regex (incremental, no alloc) | `keydo_stdx::rope::{Regex, RegexBuilder, Config}` + `RopeSliceExt::regex_input_at{,_bytes}` — the exact Helix `regex-cursor` surface |
| Prompt input field (editing, prefix) | `crates/keydo_core/src/tui/widget/input_line.rs` (`InputLine`, used by `keydo_picker`) |
| Docked widget above status line | `WindowOps::add_docked_focus` / `add_docked_render`, `DockPosition::Bottom`. Status line is priority `100`; search prompt takes a **lower** priority so it renders between editor and status line |
| Cross-widget editor mutation from a focused prompt | `WidgetDispatch::Main` — a widget action that targets the main (editor) widget regardless of focus. `ctx.dispatch().dispatch_action_to(window_id, invocation)` (command palette precedent) |
| Keystream claim w/ synchronous `&mut Editor` | `WidgetActionOutcome::claim(...)`, proven by find-char `f`/`t` in `keydo_helix_movement` |
| Selection transforms | `editor.document.selection` + `crate::selection` free fns (`split_on_newline`, `trim_selections`, …); add `select_on_matches`/`split_on_matches`/`keep_matching` next to them |
| Per-view / per-window state | `Extensible` bags on `Document` (per view) and `Window` (per window) — shipped (extensibility WS3) |

Nothing in the core path needs to change for the must-have set except adding the
regex selection helpers and the new actions. The decoration pipeline (WS1) is
**not** a blocker for the core.

## 3. Architecture

### 3.1 Prompt: focusable docked widget + `Main`-dispatched editor actions (primary)

```
plugins/keydo_buffer_search/
  Cargo.toml                # dep: keydo_core, keydo_stdx, regex-cursor (workspace)
  src/
    lib.rs                  # Plugin: register actions, keymap layer, SearchMode
    widget.rs               # SearchPromptWidget (Focusable): owns InputLine + history
    mode.rs                 # SearchMode (register_mode!) for the prompt widget
    engine.rs               # regex build (smart-case) + match iteration over rope
    actions/
      prompt.rs             # OpenSearch / OpenSearchBackward (open the prompt)
      preview.rs            # SearchPreview (Main-dispatched, live, moves selection)
      navigate.rs           # SearchNext/Prev, ExtendSearchNext/Prev (read last-search)
      word.rs               # SearchSelection (*) / SearchSelectionPlain (A-*)
      regex_select.rs       # SelectRegex (s), SplitSelection (S), Keep (K), Remove (A-K)
      multi.rs              # SelectAllMatches (headline), AddNextOccurrence (Cmd-D-like)
```

Flow:

1. `/` → `OpenSearch` (plugin or editor action). Snapshots editor's current
   selection + view offset into the prompt widget, spawns `SearchPromptWidget`
   docked Bottom (priority < status line), `set_focus` + `push_mode(SearchMode)`.
2. Each keystroke edits the `InputLine`. On change, the widget dispatches
   `SearchPreview { query, direction, origin }` with `WidgetDispatch::Main` →
   runs against `&mut Editor`, recomputes the first match from `origin`, sets the
   primary selection to it (live incremental jump). Invalid regex → no-op + flag
   the prompt (red), don't move.
3. `Enter` → commit: write the pattern to last-search state (§6), pop mode, remove
   widget, restore focus to editor. Selection stays on the match.
4. `Esc` → dispatch a restore action (`origin` selection + view), pop mode, remove
   widget.
5. `?` → `OpenSearchBackward` identical with `direction = Backward`.

Prompt extras reused from `InputLine` / added: history (`Ctrl-p`/`Ctrl-n`,
`Up`/`Down`), `Ctrl-w` delete word, `Ctrl-u`/`Ctrl-k`, `Ctrl-r` insert register,
`Ctrl-s` insert word under cursor. History + last-search live in the Window bag.

**Why this over a keystream claim on the editor:** a polished prompt (history,
register insert, word-delete, cursor editing) belongs in a real widget with
`InputLine`, not crammed into a claim closure. `WidgetDispatch::Main` is the
sanctioned, shipped path to reach the editor while the prompt holds focus.

**Fallback if per-keystroke `Main` dispatch proves laggy or mis-ordered:**
Option B — `/` is a `WidgetTarget<Editor>` action that *claims the keystream*
(find-char pattern), giving synchronous in-order `&mut Editor`; a tiny docked
render widget shows the query read from the `Document` bag. Less polished prompt,
zero dispatch latency. Decide after measuring §10.1.

### 3.2 Engine (`engine.rs`)

```rust
// Smart-case: case-insensitive unless the pattern has an uppercase char (Helix).
fn build(pattern: &str, smart_case: bool) -> Result<Regex, _>;
// Iterate match char-ranges over a rope slice, optionally bounded to a range.
fn matches<'a>(re: &Regex, slice: RopeSlice<'a>, bound: Range<usize>)
    -> impl Iterator<Item = std::ops::Range<usize>> + 'a; // via regex_input_at
// Next/prev match from a position, honoring wrap-around.
fn next_match(re: &Regex, slice: RopeSlice, from: usize, dir: Direction, wrap: bool)
    -> Option<std::ops::Range<usize>>;
```

All built on `RopeSliceExt::regex_input_at` — no rope-to-string allocation, same as
Helix.

### 3.3 New core selection helpers (`crates/keydo_core/src/selection.rs`)

Mirror the existing free fns; the regex commands are just these plus a prompt:

```rust
pub fn select_on_matches(slice, &Selection, &Regex) -> Option<Selection>; // s
pub fn split_on_matches(slice, &Selection, &Regex) -> Option<Selection>;  // S (delimiters excluded)
pub fn keep_matches(slice, &Selection, &Regex, remove: bool) -> Option<Selection>; // K / A-K
```

Editor wrappers next to `split_selection_on_newline`:
`select_regex`, `split_selection`, `keep_selections`, `remove_selections`,
`search_next(dir, extend)`, `select_all_matches(&Regex)`.

## 4. Feature breakdown & keymap

### Phase 1 — must-have (mirror Helix core)

| Key | Mode | Command | Behavior |
|-----|------|---------|----------|
| `/` | normal, select | `OpenSearch` | prompt, incremental jump, Enter commits to last-search, Esc restores sel+view |
| `?` | normal, select | `OpenSearchBackward` | same, backward |
| `n` | normal | `SearchNext` | move primary to next match (replace), wrap-around |
| `N` | normal | `SearchPrev` | move primary to prev match |
| `n` | select | `ExtendSearchNext` | **push** next match as a new cursor |
| `N` | select | `ExtendSearchPrev` | push prev match |
| `*` | normal, select | `SearchSelection` | last-search ← `\b`-wrapped, regex-escaped selection(s), joined `\|` |
| `A-*` | normal, select | `SearchSelectionPlain` | same, no `\b` |

Engine, smart-case (default on, config `editor.search.smart-case`), wrap-around
(default on, config `editor.search.wrap-around`), last-search state (§6),
invalid-regex handling.

### Phase 2 — multi-cursor regex (the reason this editor exists)

| Key | Mode | Command | Behavior |
|-----|------|---------|----------|
| `s` | normal, select | `SelectRegex` | prompt; one cursor per match **inside** current selections |
| `S` | normal, select | `SplitSelection` | prompt; split each selection at matches (matches excluded) |
| `K` | normal, select | `KeepSelections` | prompt; keep only selections whose text matches |
| `A-K` | normal, select | `RemoveSelections` | inverse of `K` |

These reuse the prompt widget in a "regex apply" mode (live preview = re-run the
transform from the snapshot each keystroke; Esc restores). `A-s`
(`split_selection_on_newline`) already exists in helix-movement — leave it there.

### Phase 3 — out-polish Helix (headline native-multi-cursor wins)

| Key | Command | Behavior |
|-----|---------|----------|
| `A-/` (or bind freely) | `SelectAllMatches` | prompt; set selection to **every** match in the buffer — Helix's `%s<ret>` as one key (VSCode `Cmd-Shift-L`) |
| `Cmd-D`-style | `AddNextOccurrence` | select word under cursor (or extend current), add the next occurrence as a cursor; repeatable. Composes `*` + select-mode `n` into one key |
| — | `OperateOnNextMatch` (gn-like) | select next match of last-search as a range so any operator (`c`/`d`) hits it; dot-repeatable. Highest-leverage Neovim steal |

### Phase 4 — nice-to-have (deferred, some gated on infra)

- **Highlight-all live preview** — dim all other matches while typing. Gated on the
  decoration pipeline (§7).
- In-prompt candidate step (`Ctrl-g`/`Ctrl-t`) without committing.
- Search offsets (`/pat/e`), `g*`/`g#` substring variants.
- Live `:s` substitution preview (inccommand) — separate substitute plugin; multi-
  cursor makes previewing every match at once natural.

## 5. Multi-cursor semantics to get exactly right

- `/` and `n`/`N` operate on `selection.primary()` only and **replace** — they do
  not fan out. `/` collapses working focus to the primary like Helix.
- select-mode `n`/`N` **accumulate** — this is the search→multi-cursor path; the
  new range becomes primary, old ranges retained, normalized for overlaps.
- `s`/`S`/`K`/`A-K` are the within-selection regex machinery and matter more here
  than `/` itself.
- Collapse-to-one stays `,` (`keep_primary_selection`, already in helix-movement) —
  not Escape. Escape only closes the prompt; it never drops cursors.

## 6. Last-search state & registers

No register system exists yet (global scope is deferred in extensibility WS3).
Park last-search + prompt history in the **Window** `Extensible` bag (shipped):

```rust
struct SearchState { pattern: Option<String>, direction: Direction, history: Vec<String> }
```

`n`/`N`/`*`/`AddNextOccurrence` read it; the prompt writes it on Enter. When a real
register system lands, migrate the `/` register onto it (note for future). Don't
build a speculative global register layer now.

## 7. Rendering: what's free vs blocked

- **Free today:** committed matches and the active incremental match are real
  `Range`s in the selection → rendered by the existing selection highlight. `/`,
  `n`/`N`, `s`, select-all — all visible with zero new render code.
- **Blocked:** a *dimmed overlay of the other, not-yet-selected matches* during
  typing. The plugin render seam (`Pipeline<RenderCtx, Decorations>`, extensibility
  WS1) is **not started** — this is the same blocker as Flash. `DecorationManager`
  exists but has no plugin registration, and `OverlayHighlights` /
  `collect_overlay_highlights` is computed but never applied (`overlay_style` is
  always default in `Document::render_text`). So highlight-all-preview is Phase 4,
  landing with the decoration pipeline. **The core search ships without it.**

## 8. Risks / open questions

1. **`Main`-dispatch latency/ordering per keystroke** (§3.1). Dispatch is staged
   onto the event loop; verify the preview lands within one frame and stays ordered
   against fast typing. If not → Option B keystream claim. *Resolve by prototyping
   the preview path first.*
2. **View-offset restore on Esc.** Need to confirm the plugin can snapshot and
   restore the editor's `view_position` (scroll). If `WindowOps`/editor doesn't
   expose it, add a getter/setter. Helix restores scroll on abort; we should too.
3. **Prompt as a docked focusable in a custom mode** routing keys correctly while
   the editor is unfocused — model on `keydo_command_palette` (proven) rather than
   inventing.
4. **`Document` bag vs `Window` bag for transient prompt state** — query lives in
   the widget; only committed last-search/history go in the Window bag.

## 9. Suggested implementation order

1. `engine.rs` + the three `selection.rs` regex helpers + unit tests (pure, no UI).
2. `SearchNext`/`SearchPrev` + a temporary last-search seeded from a hardcoded
   string — proves engine + selection write end-to-end with no prompt.
3. `SearchPromptWidget` + `SearchMode` + `OpenSearch`/`?` + `SearchPreview` via
   `Main` dispatch — the incremental `/`. **Validate risk §8.1 here.**
4. Esc/Enter commit + last-search + history (Window bag). Phase 1 done.
5. `*`/`A-*`, then Phase 2 regex commands (reuse prompt in apply mode).
6. Phase 3 headline commands (`SelectAllMatches`, `AddNextOccurrence`,
   `OperateOnNextMatch`).
7. Phase 4 highlight-all — only after the decoration pipeline lands (coordinate
   with Flash; see [[flash-plugin-plan]]).
```
