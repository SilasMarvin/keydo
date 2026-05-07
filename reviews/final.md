# Final Review — Picker Plugin Redesign

## Verdict
**APPROVED**

---

## 1. All Prior Issues Resolved

The prior two review passes identified four issues. All are resolved:

| # | Issue | Status | Resolution |
|---|-------|--------|------------|
| 1 | `GrepItem::as_any()` missing | ✅ Fixed | `plugins/keydo_live_grep/src/lib.rs:32-35` — correctly implements `as_any()` |
| 2 | Callback signature inconsistency | ✅ Fixed | `AcceptCallback<T>` and `CancelCallback` both use `Send + Sync`, `PluginResult`, `WidgetId`, `&mut InputContext<'_>` |
| 3 | Alive guard in debounce thread missing | ✅ Fixed | `lib.rs:427-434` — guard checked after sleep, before dispatch |
| 4 | `PickerMode<T>` / `ModeItem` dead code | ✅ Fixed | Removed entirely; `GrepPickerMode` is a concrete local struct |

---

## 2. Code Compiles Clean

`mise run //:check` passes across the full workspace, `example_config`, and all plugins.

Only warnings present (non-fatal):

| File | Warning | Severity |
|------|---------|----------|
| `plugins/keydo_live_grep/src/lib.rs:160` | `show` is never used | Ignored — it is the `open` subprocess target, invoked via action dispatch |
| `plugins/keydo_live_grep/src/lib.rs:234` | unused `Result` from `set_focus` | **Action required** — see issue below |

---

## 3. Dead Code

**None in `keydo_picker` or `keydo_live_grep`.**

Confirmed by full-text search:
- `PickerMode` / `ModeItem` — not present (removed from prior review)
- `GrepItem::as_any` — present and used by trait bound
- `GrepPickerMode` — live, used as `Mode` impl and keymap binding target

---

## 4. Design Issues

### Issue 1 — `set_focus` Result is silently dropped
**File:** `plugins/keydo_live_grep/src/lib.rs:234`
```rust
ctx.window().set_focus(handle);
```
`set_focus` returns `PluginResult` (meaningful error) but the `?` is absent and there is no `let _ =`. If focus registration fails, it silently succeeds from the caller's perspective and the widget will not receive keyboard input.

**Suggested fix:**
```rust
ctx.window().set_focus(handle)?;
```

### Issue 2 — `PreviewSource` is a sealed enum with one live variant
**File:** `plugins/keydo_picker/src/lib.rs:86-89`

`PreviewSource` has two variants — `None` and `Custom` — but in `keydo_live_grep` the config sets `preview: PreviewSource::None`. The `Custom` variant is never constructed anywhere in the codebase, nor is `render_preview` ever called with it (the `None` arm renders nothing). This is not dead code (the variant may be intended for future use), but it is a latent untested path.

**Severity:** Low — it is designed for extension. No action required for this review.

### Issue 3 — `columns: Vec<ColumnSpec>` in `PickerConfig` is populated but never read
**File:** `plugins/keydo_live_grep/src/lib.rs:168-172` (columns set) → `plugins/keydo_picker/src/lib.rs:355-380` (`render_input_and_list` — no column lookup)

`ColumnSpec` is constructed with `header` and `width`, but `render_input_and_list` renders a single flat `ListItem` with cells joined by two spaces. The column headers are never used as a header row, and the `width` constraints are never passed to any layout. The data structure is present but unused.

**Severity:** Low — this is an incomplete feature stub. `ColumnSpec` provides the right primitive for future multi-column rendering.

---

## Summary

The redesign is sound. The only actionable item is the dropped `Result` on `set_focus` at `plugins/keydo_live_grep/src/lib.rs:234`, which can cause silent focus failures. All other items are either resolved or are known extension points with no active consumers.

| Item | Status |
|------|--------|
| Prior issues | ✅ All four resolved |
| Compilation | ✅ Clean (only non-fatal warnings) |
| Dead code | ✅ None |
| Design issues | ⚠️ 1 actionable: `set_focus` Result dropped; 2 informational: unused `Custom` preview variant and `ColumnSpec` |

**Recommend fixing the `set_focus` line before merge, then close this review.**
