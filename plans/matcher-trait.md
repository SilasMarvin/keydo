# Implementation Plan: Matcher Trait Abstraction for `keydo_picker`

## Approach

Introduce a `PickerMatcher<T: PickerItem>` trait that encapsulates all matching/filtering/snapshot logic currently baked into `Nucleo<PickerEntry<T>>`. Two concrete implementations are provided: `NucleoMatcher<T>` (current fuzzy-filtering behavior) and `NoOpMatcher<T>` (sequential list navigation, no filtering). `PickerWidget<T>` becomes parameterized over a `M: PickerMatcher<T>` type parameter (not a trait object), keeping zero-cost abstraction. The trait owns the snapshot type, the injector, and all mutation methods, so callers never see nucleo internals. `PickerInjector<T>` stays as the public push API but is generic over the matcher's column storage (abstracted behind `MatcherInjector<T>`). The refactor is done in five bounded steps, each compiling and testable before the next.

---

## Files to Edit

| File | Change | Why |
|------|--------|-----|
| `plugins/keydo_picker/src/lib.rs` | Split into multiple modules; remove direct nucleo types from `PickerWidget` field; update imports | Prepare for trait introduction; keep the bulk of logic |
| `plugins/keydo_picker/Cargo.toml` | No change | `nucleo` stays a dep of `keydo_picker` only (new matchers live here too) |
| `plugins/keydo_live_grep/src/lib.rs` | Update `PickerWidget::<GrepItem>` uses to `PickerWidget<NucleoMatcher<GrepItem>>` in action registrations only; rest unchanged | Type alias covers most usages |

---

## New Files

| File | Purpose | Why this is its own module |
|------|---------|---------------------------|
| `plugins/keydo_picker/src/matcher.rs` | `PickerMatcher` trait, `PickerSnapshot<T>`, `MatcherInjector<T>`, `PickerEntry<T>` | Core abstraction lives here; no other module needs these types |
| `plugins/keydo_picker/src/matchers/nucleo_matcher.rs` | `NucleoMatcher<T>` implementation | Contains all nucleo-specific setup, tick, restart; isolates the heavy dep |
| `plugins/keydo_picker/src/matchers/noop_matcher.rs` | `NoOpMatcher<T>` implementation | Self-contained; no dep on nucleo at all |
| `plugins/keydo_picker/src/matchers.rs` | `pub use` for both implementations | Re-exports are intentional here — allows `keydo_picker::matchers::*` for public convenience |
| `plugins/keydo_picker/src/lib.rs` | Shrinks to module wiring + `PickerWidget`, `PickerInjector`, `PickerConfig`, `PickerItem`, callbacks | All nucleo-specific and matcher-specific code moves to submodules |

---

## Module Structure

```
plugins/keydo_picker/src/
    lib.rs                 ← PickerWidget, PickerInjector, PickerConfig, PickerItem, callbacks, module re-exports
    matcher.rs             ← PickerMatcher trait, PickerSnapshot<T>, MatcherInjector<T>, PickerEntry<T>
    matchers/
        mod.rs             ← pub use nucleo_matcher::*; pub use noop_matcher::*;
        nucleo_matcher.rs  ← NucleoMatcher<T>
        noop_matcher.rs    ← NoOpMatcher<T>
```

---

## Trait Definitions

### `matcher.rs`

```rust
// ── MatcherInjector ──────────────────────────────────────────────────────────
// Cloneable handle for pushing items into a matcher from any thread.

pub struct MatcherInjector<T: PickerItem> {
    inner: Box<dyn MatcherInjectorInner<T>>,
}

trait MatcherInjectorInner<T: PickerItem>: Send + Sync {
    fn push(&self, entry: PickerEntry<T>);
    fn clone_box(&self) -> Box<dyn MatcherInjectorInner<T>>;
}

impl<T: PickerItem> MatcherInjector<T> {
    pub fn push(&self, item: T) {
        let entry = PickerEntry { item };
        self.inner.push(entry);
    }
}

impl<T: PickerItem> Clone for MatcherInjector<T> {
    fn clone(&self) -> Self {
        Self { inner: self.inner.clone_box() }
    }
}

// ── PickerEntry ────────────────────────────────────────────────────────────────
// Wraps the user's item; carries the text used for matching.

pub struct PickerEntry<T: PickerItem> {
    pub item: T,
}

impl<T: PickerItem> PickerEntry<T> {
    pub fn new(item: T) -> Self {
        Self { item }
    }
}

// ── PickerSnapshot ────────────────────────────────────────────────────────────
// Abstracted snapshot produced by the matcher. Iterates matched items.

pub struct PickerSnapshot<T: PickerItem> {
    inner: Box<dyn PickerSnapshotInner<T>>,
}

trait PickerSnapshotInner<T: PickerItem>: Send + Sync {
    fn matched_item_count(&self) -> usize;
    fn matched_items(&self, range: Range<usize>) -> Box<dyn Iterator<Item = &PickerEntry<T>> + '_>;
    fn get_item(&self, idx: usize) -> Option<&PickerEntry<T>>;
}

impl<T: PickerItem> PickerSnapshot<T> {
    pub fn matched_item_count(&self) -> usize {
        self.inner.matched_item_count()
    }

    pub fn matched_items(&self, range: Range<usize>) -> Box<dyn Iterator<Item = &PickerEntry<T>> + '_> {
        self.inner.matched_items(range)
    }

    pub fn get_item(&self, idx: usize) -> Option<&PickerEntry<T>> {
        self.inner.get_item(idx)
    }
}

// ── PickerMatcher trait ────────────────────────────────────────────────────────
// All matching/filtering logic lives behind this trait.

pub trait PickerMatcher<T: PickerItem>: Send + Sync + 'static {
    /// Returns a snapshot of the current matching results.
    fn snapshot(&self) -> PickerSnapshot<T>;

    /// Advances the matcher (tick for nucleo, no-op for NoOp). Call once per render frame.
    fn tick(&mut self, timeout_ms: u64);

    /// Restarts the item stream, clearing all prior items. The injector returned
    /// is the new active handle; old injectors are disconnected.
    fn restart(&mut self) -> MatcherInjector<T>;

    /// Returns the currently active injector.
    fn injector(&self) -> MatcherInjector<T>;

    /// Number of total items currently held by the matcher (before matching).
    fn total_item_count(&self) -> usize;
}
```

### `matchers/nucleo_matcher.rs`

```rust
pub struct NucleoMatcher<T: PickerItem> {
    inner: Nucleo<PickerEntry<T>>,
    injector: MatcherInjector<T>,
}

impl<T: PickerItem> PickerMatcher<T> for NucleoMatcher<T> {
    fn snapshot(&self) -> PickerSnapshot<T> {
        PickerSnapshot::new(NucleoSnapshotInner(self.inner.snapshot()))
    }

    fn tick(&mut self, timeout_ms: u64) {
        let _ = self.inner.tick(timeout_ms);
    }

    fn restart(&mut self) -> MatcherInjector<T> {
        self.inner.restart(true);
        let new_injector = NucleoInjectorInner {
            inner: self.inner.injector(),
        };
        MatcherInjector {
            inner: Box::new(new_injector),
        }
    }

    fn injector(&self) -> MatcherInjector<T> {
        self.injector.clone()
    }

    fn total_item_count(&self) -> usize {
        self.inner.snapshot().item_count() as usize
    }
}
```

### `matchers/noop_matcher.rs`

```rust
pub struct NoOpMatcher<T: PickerItem> {
    items: Vec<PickerEntry<T>>,
    injector: MatcherInjector<T>,
}

impl<T: PickerItem> PickerMatcher<T> for NoOpMatcher<T> {
    fn snapshot(&self) -> PickerSnapshot<T> {
        PickerSnapshot::new(NoOpSnapshotInner {
            items: Arc::new(Mutex::new(self.items.clone())),
        })
    }

    fn tick(&mut self, _timeout_ms: u64) {
        // No-op: matching is instantaneous and synchronous.
    }

    fn restart(&mut self) -> MatcherInjector<T> {
        self.items.clear();
        let injector = NoOpInjectorInner {
            items: Arc::new(Mutex::new(Vec::new())),
        };
        MatcherInjector {
            inner: Box::new(injector),
        }
    }

    fn injector(&self) -> MatcherInjector<T> {
        self.injector.clone()
    }

    fn total_item_count(&self) -> usize {
        self.items.len()
    }
}
```

---

## Struct Definitions

### `PickerInjector<T>` (unchanged public API)

```rust
pub struct PickerInjector<T: PickerItem> {
    inner: MatcherInjector<T>,
}

impl<T: PickerItem> PickerInjector<T> {
    pub fn push(&self, item: T) {
        self.inner.push(item);
    }
}

impl<T: PickerItem> Clone for PickerInjector<T> {
    fn clone(&self) -> Self {
        Self { inner: self.inner.clone() }
    }
}
```

This struct **wraps** `MatcherInjector<T>` and is what plugin authors use. It is constructed by `PickerWidget::new()` and returned to the caller alongside the widget.

### `PickerWidget<M, T>` (parameterized over matcher type)

```rust
pub struct PickerWidget<M, T>
where
    T: PickerItem,
    M: PickerMatcher<T>,
{
    config: PickerConfig,
    input: InputLine,
    matcher: M,
    injector: PickerInjector<T>,
    selected: usize,
    on_accept: Option<AcceptCallback<T>>,
    on_cancel: Option<CancelCallback>,
    on_query_change: Option<QueryChangeCallback<T>>,
    dispatch: DispatchBus,
    debounce_gen: Arc<AtomicU64>,
    refresh_pending: Arc<AtomicBool>,
    pending_debounce_query: Arc<Mutex<Option<String>>>,
    last_handled_query: String,
    alive: Arc<AtomicBool>,
}
```

**Key design decision**: `PickerWidget` is generic over `M: PickerMatcher<T>`, not `dyn PickerMatcher<T>`. This means:
- No virtual dispatch for the hot `tick` / `snapshot` / `select_next` / `select_prev` paths.
- Each concrete matcher type gets monomorphized — zero overhead.
- The tradeoff: plugin authors who want a custom matcher must compile it into `keydo_picker` or a crate that re-exports a matcher that satisfies the trait. This is acceptable given the constraint that matchers are implementable in `keydo_picker`.

### Type aliases for the two built-in matchers

```rust
pub type NucleoPickerWidget<T> = PickerWidget<NucleoMatcher<T>, T>;
pub type NoOpPickerWidget<T> = PickerWidget<NoOpMatcher<T>, T>;
```

`keydo_live_grep` and other plugins continue to use `PickerWidget<GrepItem>` via the type alias.

---

## How `PickerWidget` Interacts with the Matcher

1. **`new()`**: Takes `config`, callbacks, and `dispatch`. Constructs the matcher via `M::new(...)` (impl on the trait or via a builder pattern). Calls `matcher.injector()` to get the initial `PickerInjector<T>` returned alongside the widget.

2. **`select_next()`**: Reads `matcher.snapshot().matched_item_count()` to clamp the selection. For `NoOpMatcher`, this equals `total_item_count()` since all items match.

3. **`select_prev()`**: Same as now — decrement with floor at 0.

4. **`on_refresh()`**: Calls `matcher.tick(10)`. For nucleo, this advances the async matcher. For NoOp, this is a no-op.

5. **`handle_query_change(query)`**: Calls `matcher.restart()` which returns the new active `MatcherInjector<T>`. Wraps it in a new `PickerInjector<T>`. Resets `selected = 0`. Invokes `on_query_change` if set.

6. **`render()`**: Calls `matcher.tick(10)` once. Gets `matcher.snapshot()`. Passes the snapshot to `render_input_and_list` and `render_preview` — both updated to accept `&PickerSnapshot<T>` instead of `&nucleo::Snapshot<PickerEntry<T>>`.

7. **`update_query()`**: For nucleo, updates the pattern via `matcher.update_pattern(query)`. For NoOp, this is a no-op (or NoOpMatcher stores the query for filtering in `snapshot()`). **Decision needed**: Does NoOp ever filter? If query-based filtering is desired for NoOp (e.g., prefix match), add `fn set_query(&mut self, query: &str)` to the trait. For now, NoOp treats query as "show everything always."

---

## How `PickerInjector` Works with Different Matchers

`PickerInjector<T>` wraps `MatcherInjector<T>` (the trait's injector type). All push calls go through `self.inner.push(PickerEntry::new(item))`. Each concrete matcher implementation provides its own `MatcherInjectorInner<T>` box and returns it when `restart()` or `injector()` is called. `PickerInjector<T>` is identical for all matchers — it is purely a public wrapper.

The `on_query_change` callback receives `&PickerInjector<T>` as before. Internally, when the widget calls `matcher.restart()`, it replaces `self.injector` with a fresh `PickerInjector` backed by the new `MatcherInjector`.

---

## Where Matcher Implementations Live

All matchers live in `plugins/keydo_picker/src/matchers/`. The module is `pub use`d from `lib.rs`:

```rust
pub mod matchers {
    pub use super::matchers::nucleo_matcher::NucleoMatcher;
    pub use super::matchers::noop_matcher::NoOpMatcher;
}
```

This allows:

```rust
use keydo_picker::PickerWidget;
use keydo_picker::matchers::NucleoMatcher;
// or
use keydo_picker::matchers::NoOpMatcher;
```

Adding a third matcher (e.g., `RegexMatcher`, `FzfMatcher`) means adding a new module in `matchers/` and a `pub use` line — no changes to `lib.rs`'s public API surface beyond the new re-export.

---

## How the Matcher is Passed to `PickerWidget`

**Decision**: Via a type parameter, not via config or runtime args. The caller chooses the matcher at compile time:

```rust
// Nucleo (fuzzy)
let (widget, injector) = PickerWidget::<NucleoMatcher<GrepItem>, GrepItem>::new(config, on_accept, None, dispatch);

// NoOp (sequential)
let (widget, injector) = PickerWidget::<NoOpMatcher<FileItem>, FileItem>::new(config, on_accept, None, dispatch);
```

To reduce verbosity, type aliases are provided:

```rust
pub type NucleoPickerWidget<T> = PickerWidget<NucleoMatcher<T>, T>;
pub type NoOpPickerWidget<T> = PickerWidget<NoOpMatcher<T>, T>;
```

Then callers use the familiar pattern:

```rust
let (widget, injector) = NucleoPickerWidget::<GrepItem>::new(config, on_accept, None, dispatch);
```

The matcher constructor is not exposed through a trait method — instead, `PickerWidget::new()` is generic over `M` and constructs it inline using `M::new()` (where `M: PickerMatcher<T>`). Each matcher implements an associated `fn new(...) -> Self` with its own constructor signature.

**Alternative considered (trait object)**: Using `Box<dyn PickerMatcher<T>>` would allow runtime matcher selection but adds heap allocation and virtual dispatch. Not worth it given that matchers are compile-time choices.

---

## How the Callback (`QueryChangeCallback`) Works with Different Matchers

The callback signature is unchanged:

```rust
pub type QueryChangeCallback<T> = Arc<dyn Fn(&str, &PickerInjector<T>) + Send + Sync>;
```

`PickerInjector<T>` is generic over `MatcherInjector<T>`, which is provided by whatever matcher is in use. The callback sender (plugin author) does not need to know which matcher is active — they just call `injector.push(item)` and the matcher handles it.

For `NoOpMatcher`, the callback should still be called on query change (to allow the plugin to populate items based on the query), but the matcher does no filtering — all items the plugin pushes are immediately visible. For nucleo, the callback populates items, nucleo filters asynchronously.

**Edge case**: `NoOpMatcher` with a non-empty query and no callback set — the list shows all items, sorted by insertion order. Behavior is well-defined.

---

## How `handle_input` Interacts with the Matcher

The `Focusable::handle_input` implementation changes minimally:

```rust
fn handle_input(&mut self, input: &TerminalInput, ctx: &mut InputContext) -> InputResult {
    if let InputResult::Handled = self.input.handle_input(input, ctx) {
        self.selected = 0;

        // Update the matcher with the new query (for nucleo; no-op for NoOpMatcher)
        self.matcher.set_query(self.input.text()); // new method on trait
        self.selected = 0;

        if self.on_query_change.is_some() {
            // debounce logic unchanged
            self.handle_query_change(query);
        }
        return InputResult::Handled;
    }
    InputResult::NotHandled
}
```

**New trait method required**: `fn set_query(&mut self, query: &str)`. For nucleo, this calls `pattern.reparse(...)`. For NoOp, this is a no-op (or stores the query for future prefix filtering).

---

## How Rendering Works with the Snapshot

`render_input_and_list` and `render_preview` change signature from:

```rust
fn render_input_and_list(
    input: &mut InputLine,
    snapshot: &nucleo::Snapshot<PickerEntry<T>>,
    selected: usize,
    ...
)
```

to:

```rust
fn render_input_and_list(
    input: &mut InputLine,
    snapshot: &PickerSnapshot<T>,
    selected: usize,
    ...
)
```

Iteration over matched items changes from:

```rust
snapshot.matched_items(0..).map(|m| m.data.item.render_row())
```

to:

```rust
snapshot.matched_items(0..).map(|e| e.item.render_row())
```

The `PickerEntry<T>` is accessed via `&e.item` (where `e` is `&PickerEntry<T>`). This is the same data layout — just the wrapper type changes.

---

## Implementation Order

### Step 1: Extract `matcher.rs` with trait + NucleoSnapshotInner adapter

- Create `plugins/keydo_picker/src/matcher.rs`.
- Move `PickerEntry<T>` here.
- Define `PickerSnapshot<T>` with a boxed inner trait.
- Define `MatcherInjector<T>` with a boxed inner trait.
- Create `NucleoSnapshotInner` wrapping `nucleo::Snapshot<PickerEntry<T>>`.
- Create `NucleoInjectorInner` wrapping `nucleo::Injector<PickerEntry<T>>`.
- **Do not change `lib.rs` yet.** This step is pure extraction with no behavior change.
- Verify: `mise run //:check` passes.

### Step 2: Define `PickerMatcher` trait with minimal required methods

- Add the `PickerMatcher<T>` trait to `matcher.rs`.
- Add required methods: `snapshot()`, `tick()`, `restart()`, `injector()`, `total_item_count()`.
- Add `set_query()` to the trait (needed for `handle_input`).
- Implement `PickerMatcher` for `NucleoMatcher<T>` in a new `matchers/nucleo_matcher.rs`.
- Implement `PickerEntry` construction in nucleo matcher.
- Move nucleo imports to the submodule.
- **Do not touch `PickerWidget` yet.**
- Verify: `mise run //:check` passes.

### Step 3: Implement `NoOpMatcher<T>` in `matchers/noop_matcher.rs`

- Implement `NoOpMatcher<T>` in `plugins/keydo_picker/src/matchers/noop_matcher.rs`.
- Uses `Arc<Mutex<Vec<PickerEntry<T>>>>` internally.
- `restart()` clears the vec.
- `tick()` is a no-op.
- `snapshot()` returns a `NoOpSnapshotInner` wrapping the vec.
- `set_query()` is a no-op.
- Add `matchers/mod.rs` with re-exports.
- Add re-exports to `lib.rs`.
- Verify: `mise run //:check` passes.

### Step 4: Refactor `PickerWidget` to use the trait

- Add type parameter `M: PickerMatcher<T>` to `PickerWidget<M, T>`.
- Change `matcher: Nucleo<...>` field to `matcher: M`.
- Change `injector: PickerInjector<T>` to hold the current injector (no longer nucleo-specific).
- Update `select_next` / `select_prev` to use `self.matcher.snapshot()`.
- Update `on_refresh` to call `self.matcher.tick(10)`.
- Update `handle_query_change` to use `self.matcher.restart()`.
- Update `render` to use `self.matcher.snapshot()` and pass to helper methods.
- Update helper methods to accept `&PickerSnapshot<T>` instead of nucleo snapshot.
- Update `handle_input` to call `self.matcher.set_query()`.
- Add type aliases `NucleoPickerWidget<T>` and `NoOpPickerWidget<T>`.
- Remove nucleo imports from `lib.rs`.
- Update `new()` to construct `M` generically — `M::new(notify)` where each impl has `new`.
- Verify: `mise run //:check` passes.

### Step 5: Update `keydo_live_grep` to use new type aliases

- Change action registration from `PickerWidget::<GrepItem>::accept` to `NucleoPickerWidget::<GrepItem>::accept`.
- Change `GrepPickerMode` type from `PickerWidget<GrepItem>` to `NucleoPickerWidget<GrepItem>`.
- Update imports in `keydo_live_grep/src/lib.rs`.
- Verify: `mise run //:check` passes. `mise test` runs all tests.

---

## Edge Cases Handled

- **Empty query with NoOpMatcher**: All items are shown. `matched_item_count() == total_item_count()`. Selection wraps or clamps correctly.
- **Empty query with NucleoMatcher**: All items match (empty pattern = match everything). Behavior unchanged.
- **Restart while debounce thread is running**: The `alive` flag guards the debounce thread. `restart()` clears the `alive` flag, so any in-flight debounce that fires after restart will exit early. For `NoOpMatcher`, restart clears the vec — items pushed by the old debounce before restart are lost (correct: the new debounce will repopulate).
- **No callback set, query changes**: `handle_query_change` calls `restart()` but skips the callback. For NoOp, items persist from prior pushes. For Nucleo, restart clears and the user sees an empty list until the next callback call.
- **Tick called on a dropped matcher**: `Nucleo` has its own `Drop` impl that shuts down the worker thread cleanly. NoOp has no threads. Safe.
- **Mismatch between `restart()` injector and prior injector**: Both `PickerInjector<T>` are clonable. Callers can hold multiple injectors. When `restart()` is called, the old injector continues to function for the old matcher's item set, but that set is no longer referenced by the widget's snapshot. The old injector for Nucleo pushes to a disconnected item stream — safe but those items are invisible.
- **Adding items without calling restart**: `injector.push()` always works. For Nucleo, items are added to the current stream and will be matched on the next tick. For NoOp, items are added to the vec. This is the same behavior as now and is intentional — restart is only needed to clear the stream, not to begin adding items.

---

## Error Paths

- **Invalid regex in nucleo callback**: The callback fires in `keydo_live_grep`. The matcher (`NucleoMatcher`) handles this — nucleo treats invalid regex as "no matches" (empty snapshot). No error propagates to `PickerWidget`.
- **Tick timeout**: Nucleo's `tick(timeout_ms)` with `timeout_ms = 10` is called on every refresh. If the worker doesn't finish in 10ms, `tick` returns `Status { running: true }`, and the worker asks for another refresh when it has. This is the same behavior as today and is correct.
- **Panic in `on_accept` callback**: Propagates to the dispatch call site. The widget is not removed (`alive` stays `true`). User presses Esc or clicks away. No special handling needed — this is consistent with current behavior.
- **Panic in `on_query_change` callback**: The debounce thread panics. `alive` is `true` (not set). The next debounce will fire normally. No resource leak.
- **NoOpMatcher with very large item set**: `NoOpMatcher` stores all items in a `Vec`. For very large sets (millions of items), this could be memory-intensive. `NoOpMatcher` is intended for small, pre-filtered lists (e.g., file trees, command palettes with known items). This is a known constraint — nucleo handles large sets. Document it.

---

## Risks & Assumptions

- **Adding more type parameters to `PickerWidget`**: The new signature is `PickerWidget<M, T>`. Action registrations in `keydo_live_grep` use the type alias so they are unaffected. However, any direct usage of `PickerWidget<...>` without a type alias will break.
- **The `new()` constructor for each matcher must be consistent**: `PickerWidget::new()` uses `M::new(...)`. If the constructor signatures for `NucleoMatcher::new` and `NoOpMatcher::new` differ, callers can't use a uniform `PickerWidget::<M, T>::new()` call site. **Resolution**: Standardize on `fn new(notify: Arc<dyn Fn() + Send + Sync>) -> Self`. `NucleoMatcher` needs this for its background thread; `NoOpMatcher` ignores it but accepts it for API consistency.
- **`set_query()` on the trait**: Adds a mutating method to the trait, which means the trait cannot be `dyn`-safe without an `UnsafeCell` interior or `RefCell`. Since `PickerWidget` is generic over the concrete type, this is fine. If we ever want `dyn PickerMatcher<T>`, we'd need to make this `&mut self` explicit (already the case) or use interior mutability. Documented as a future consideration.
- **Boxing overhead in snapshot/Injector**: `PickerSnapshot` and `MatcherInjector` both use `Box<dyn ...>` for their inner implementation. This is a fixed-size pointer-sized field — no heap allocation for the box itself beyond the pointer. The trait object overhead is one virtual call per operation, which is acceptable given that snapshot iteration (hot path) is over an `ExactSizeIterator` that uses the concrete type when called via the generic `PickerWidget<M, T>`.
- **Plugin authors implementing custom matchers**: Constrained to `keydo_picker` crate (or a crate that re-exports into `keydo_picker`'s namespace). This is acceptable given the stated constraint.
