# Marktree — plan

Goal: one primitive for *a position or range in a buffer that survives edits*, exposed as a
**public** plugin API. The forcing function is language-server integration (diagnostics, inlay
hints, document highlights), but the surface is deliberately generic — breakpoints, bookmarks,
snippet tabstops and cross-plugin UI anchors are the same problem.

Guiding constraint: **marks are public from day one.** Every decision below is made against
plugin-authored marks at plugin-authored scale, not against the handful of server-owned ranges
that would justify a simpler design.

---

## What a marktree is not sufficient for

Position tracking alone does not unblock LSP. The second half is *landing stale async results*:
a server answers for document version V while the buffer is at V+k. Dropping the response makes
hints and diagnostics flicker; using it verbatim puts them at wrong positions.

The pieces already exist and are unused. `History::mutation_epoch` is the version,
`Buffer::record_edit` already stores `(ChangeSet, version)` — but `take_pending_edits` *drains*,
so nothing retains a log. A bounded `VecDeque<(u64, ChangeSet)>` on `Buffer` plus
`changes_since(version)` (folding with the existing `ChangeSet::compose`) closes it. An async
result is mapped forward once, then inserted at current positions.

That is a sibling workstream, not part of this one. Noted here so it is not rediscovered later.

---

## Prior art, and what we take from each

| | Helix | Neovim | Here |
|---|---|---|---|
| structure | `Vec<Diagnostic>` | B-tree, relative keys | B-tree, relative keys |
| coordinates | char offsets | `(row, col)` | char offsets |
| ranges | `Range<usize>` on the item | two linked point-marks + intersection index | first-class, `max_end` augmented |
| tracked across edits | diagnostics, inlay hints, document highlights | everything (public API) | everything (public API) |
| undo restoration | none | `undo_restore`, default true | `undo_restore`, default true |

**From Helix: the gravity pairing.** `helix-view/src/document.rs` maps diagnostic starts with
`Assoc::After` (or `BeforeWord` when the range starts at a word) and ends with `Assoc::Before`
(or `AfterWord`). Our defaults are that pairing — shipped behavior, not a guess. See
[Normalization](#normalization) for the invariant it does *not* preserve on its own.

**From Helix: collapse handling.** Their `retain_mut` drops a diagnostic whose range collapses,
except explicitly zero-width ones. We generalize this to the `invalidate` axis below.

**From Neovim: the two-axis invalidation policy**, quoted from `runtime/doc/api.txt`:

> • invalidate: (boolean) Indicates whether to hide the extmark if the entirety of its range is
> deleted. […] If "undo_restore" is false, the extmark is deleted instead.
>
> • undo_restore: (default: true) Restore the exact position of the mark if text around the mark
> was deleted and then restored by undo.

**Against Neovim: `(row, col)` positions.** `MTPos` is two fields, so every shift is a
conditional two-field compose — that is why `relative`/`unrelative`/`compose` exist as helpers
and why `marktree_splice` is 196 lines. Our `ChangeSet` is already in char space and ropey
converts char↔line in O(log n), so flat char offsets make the splice scalar arithmetic.

**Against Neovim: ranges as paired point-marks.** Ranges were retrofitted onto pairs of points,
and the intersection index is the consequence: ~430 lines of dedicated functions in
`marktree.c`, plus bookkeeping threaded through `split_node`, `merge_node`, both pivots, and
`marktree_del_itr`. First-class ranges with a `max_end` subtree augmentation delete all of it and
answer the one query the renderer actually asks.

**Against Helix: not tracking user-owned marks at all.** Their DAP breakpoints are
`HashMap<PathBuf, Vec<Breakpoint>>` with a plain `line: usize`, never remapped on any
transaction — edit above a breakpoint and it points at the wrong line. That is the failure mode
a public mark API exists to prevent, and it is already in this repo: `keydo_git`'s
`DecorationProvider` reads hunks carrying absolute `new_lines: Range<usize>`
(`plugins/keydo_git/src/decoration.rs:77`) that nothing remaps, so an edit above a hunk paints
the wrong lines until the async diff recomputes.

### Why not an off-the-shelf crate

Order-statistic B-trees (`indexset`, `btree-slab`) and interval trees (`iset`, `nodit`,
`rust-lapper`) all key by **absolute** value. None supports "shift every key ≥ P by δ" in
sublinear time — which *is* the marktree. With absolute keys a splice is remove-and-reinsert per
affected mark, `O(k log n)`, strictly worse than a flat `Vec`'s `O(k)` memmove. Zed's `sum_tree`
is closest in spirit but has no official crates.io release, and its anchors reference the
insertion that created the surrounding text (CRDT fragment ids), which is unavailable without
adopting Zed's buffer wholesale.

### Why a B-tree rather than a sorted Vec

Decided, with the tradeoff stated so it is not re-litigated. A sorted `Vec` splice is `O(log n)`
search + `O(k)` fixups + an `O(n)` tail shift — microseconds at diagnostic scale, and it is the
structure Helix ships. The B-tree is chosen for **public-API scale**: plugin-authored marks are
not bounded by what a language server sends, and Neovim's counts (one mark per indent level per
line, one per hunk line) come precisely from marks being public.

The cost of the choice is explicit in [Risks](#risks): ~700–900 lines whose failure mode is a
silently wrong position. The mitigation is that `Mark` is owned and no query leaks a borrow into
tree storage, so the structure stays replaceable behind an unchanged API if the bet is wrong.

---

## Coordinates and the range type

Marks are keyed by **flat char offset**, matching `ChangeSet`, `Selection`, and every existing
position in the codebase.

Ranges use the existing `keydo_stdx::range::Range<T = usize>` (`range.rs:8`) — already `Copy`,
already documented as "a range of `char`s within the text", already impls `RangeBounds` so it
slices ropes directly. `Mark` stays `Copy` with no new vocabulary type. (`std::ops::Range` is
still not `Copy` on the pinned 1.95.0 toolchain under edition 2024; the `Copy` range types in
`core::range` remain unstable.)

Two traps in that type:

- It collides by name with `std::ops::Range` and `selection::Range`. Inside the mark module,
  import `keydo_stdx::range::Range` unqualified and fully-qualify the other two.
- `Range::contains` (`range.rs:14`) uses an **inclusive** end (`other.end <= self.end`). Mark
  overlap is half-open. Do not implement `overlapping` in terms of it.

---

## Types

### Namespace

```rust
/// A plugin's mark namespace. Typed so two plugins cannot collide; named so marks
/// are attributable in listings, config, and cap diagnostics.
pub trait MarkNamespace: Any + Send + Sync {
    const NAME: &'static str;
    type Payload: Send + Sync + 'static;

    fn defaults() -> MarkOptions { MarkOptions::default() }
}

/// Assigned on first use, starting at 1. Packed into every MarkId.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NamespaceId(u16);
```

The associated `Payload` is what keeps the "marks may later supplant the decoration seam" door
open at zero present cost: a mark-walking renderer needs only a second trait with **one vtable
per namespace**, never per mark.

### Mark

```rust
/// Opaque, stable, never reused — process-wide. Packs NamespaceId(u16) | seq(u48).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MarkId(NonZeroU64);

/// What every positional query yields. Copy, owned — never a borrow into tree storage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mark {
    pub id: MarkId,
    pub range: Range,
    pub flags: MarkFlags,
}

impl Mark {
    pub fn is_point(&self) -> bool { self.range.start == self.range.end }
    pub fn is_valid(&self) -> bool { !self.flags.contains(MarkFlags::INVALID) }
}

bitflags! {
    pub struct MarkFlags: u8 {
        /// Range was fully deleted; hidden from queries unless explicitly included.
        const INVALID = 1 << 0;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MarkOptions {
    /// Gravity of `range.start`. For a point mark this is the *only* gravity used.
    pub start_assoc: Assoc,
    /// Gravity of `range.end`. Ignored when `range.start == range.end`.
    pub end_assoc: Assoc,
    /// Hide (do not delete) the mark when its entire range is deleted.
    pub invalidate: bool,
    /// Restore exact position if surrounding text is deleted and then restored by undo.
    pub undo_restore: bool,
}

impl Default for MarkOptions {
    fn default() -> Self {
        Self {
            start_assoc: Assoc::After,
            end_assoc: Assoc::Before,
            invalidate: false,
            undo_restore: true,
        }
    }
}
```

`Assoc` is the existing enum from `transaction.rs:38`, reused rather than reinvented — its
`AfterSticky`/`BeforeWord` variants are exactly what snippet tabstops and completion anchors
need, and reuse means marks and selections map identically by construction.

#### MarkId allocation

The `seq` counter is a **process-global** `AtomicU64`, not per-tree and not per-store. This is
load-bearing in three places:

- Ids are unique across buffers, so a `MarkId` handed to `MarkStore::resolve` on the wrong
  buffer returns `None` instead of silently yielding a different mark's position. `resolve` is
  the one API where a bare id crosses a plugin boundary, so a silent wrong answer there is the
  worst available failure.
- `drop_namespace::<N>()` followed by `get_mut::<N>()` cannot restart the counter, so ids are
  genuinely never reused. The salvage edge cases below depend on that.
- Bulk loads reserve a block in one fetch-add, so the atomic is not per-mark in the hot path.

`NamespaceId` starts at 1 so the packed `NonZeroU64` cannot be zero. `seq` exhaustion (2⁴⁸
marks in one process) panics.

#### Collapse matrix

What happens when a mark's entire range is deleted. The last row's rule is forced, not chosen:
nothing could ever un-hide a mark that is invalidated but never restored.

| `invalidate` | `undo_restore` | result |
|---|---|---|
| false | false | collapses to a live zero-width point |
| false | true | collapses to a live zero-width point; undo restores the range |
| true | false | **removed outright** |
| true | true | zero-width + `INVALID`; undo restores the range and clears the flag |

### Normalization

Mapping both endpoints independently through `update_positions` **does not preserve
`start <= end`**, and the default gravity pairing is where it breaks. Two traced cases:

- *Point mark at 50, insert "abc" at 50.* The `Retain(50)` arm's guard is `old_end > pos`, so
  `50 > 50` fails and both endpoints fall through to the `Insert` arm (`transaction.rs:487`),
  which returns `new_pos + assoc.insert_offset(s)`: 53 for `After`, 50 for `Before`. Result
  `Range { start: 53, end: 50 }`.
- *Mark `[5,7]`, replace `4..10` with "xyz".* Both endpoints hit the replace arm
  (`transaction.rs:486`); `After` yields 7, `Before` yields 4. Result `Range { start: 7, end: 4 }`.

An inverted range reads as empty through `Range::is_empty`, breaks the `max_end` augmentation
(a subtree's cached max falls below its own key), and violates the structural invariant below.
The first case is not a corner — it is *every* point mark the moment anyone types at it, and
point marks are first-class here (breakpoints, tabstops, the `invalidate: false` collapse row).

Two rules, both mandatory:

1. **A point mark maps through a single position** using `start_assoc`; `end_assoc` is ignored.
   A point with two opposing gravities has no coherent meaning.
2. **A range mark maps both endpoints, then normalizes**: `end = end.max(start)`.

This is a deliberate deviation from the oracle — see [Testing](#testing).

### MarkTree

```rust
impl<P> MarkTree<P> {
    // ---- mutation ----
    pub fn insert(&mut self, range: Range, payload: P) -> MarkId;
    pub fn insert_with(&mut self, range: Range, opts: MarkOptions, payload: P) -> MarkId;

    /// Bulk-load. `marks` must be sorted by start (debug-asserted). Builds nodes
    /// directly rather than performing m separate descents.
    pub fn extend(&mut self, marks: impl IntoIterator<Item = (Range, P)>);

    /// The dominant language-server write: clear and bulk-load in one pass.
    pub fn replace_all(&mut self, marks: impl IntoIterator<Item = (Range, P)>);

    pub fn remove(&mut self, id: MarkId) -> Option<P>;
    pub fn retain(&mut self, f: impl FnMut(Mark, &P) -> bool);

    /// Explicit reposition. Bumps the mark's generation, which makes a pending
    /// salvage entry for it stale — see Undo restoration.
    pub fn relocate(&mut self, id: MarkId, range: Range) -> bool;
    pub fn clear(&mut self);

    // ---- splice ----
    /// Map every mark through `changes`, then normalize. Appends salvage entries for
    /// `undo_restore` marks.
    pub(crate) fn apply(&mut self, changes: &ChangeSet, salvage: &mut Vec<SalvageEntry>);

    // ---- queries ----
    pub fn get(&self, id: MarkId) -> Option<Mark>;
    pub fn payload(&self, id: MarkId) -> Option<&P>;
    pub fn payload_mut(&mut self, id: MarkId) -> Option<&mut P>;

    /// Marks intersecting `range`, half-open, ordered by (start, id). A zero-width
    /// mark at `range.start` is included; one at `range.end` is not.
    pub fn overlapping(&self, range: Range) -> impl Iterator<Item = Mark> + '_;

    /// Fused variant. The render path wants both and should not pay a slotmap lookup
    /// per mark.
    pub fn overlapping_with(&self, range: Range) -> impl Iterator<Item = (Mark, &P)> + '_;

    /// Marks whose range contains `pos`, plus point marks exactly at `pos`. Defined
    /// independently of `overlapping` — an empty range cannot express it, since a point
    /// at `pos` would be simultaneously included (as `range.start`) and excluded
    /// (as `range.end`).
    pub fn at(&self, pos: usize) -> impl Iterator<Item = Mark> + '_;

    /// Document-order stepping — the `]d` / `[d` primitive.
    pub fn next_from(&self, pos: usize) -> Option<Mark>;
    pub fn prev_from(&self, pos: usize) -> Option<Mark>;

    pub fn iter(&self) -> impl Iterator<Item = Mark> + '_;
    pub fn len(&self) -> usize;
    pub fn is_empty(&self) -> bool;
}
```

**Payloads live outside the tree**, in a slotmap keyed by `MarkId`. Three reasons: nodes stay
positions-and-ids only and therefore cache-dense (the entire justification for the tree); `P` can
be large without bloating nodes; and payload borrows stay valid across a splice, because the
splice only moves positions. That is why `payload_mut` returning a borrow does not violate the
no-borrows-into-storage rule — a different structure, which the splice never touches.

`extend` and `replace_all` return nothing. Returning `Vec<MarkId>` allocates on every bulk load
for a value the dominant caller discards; a caller that needs to correlate its input puts its own
key **in the payload**.

Ordering is `(start, id)` **within one namespace**. Each namespace has its own tree, so no query
iterates across namespaces and no cross-namespace order is defined — `NamespaceId` assignment
follows plugin initialization order and nothing may depend on it. Render precedence is
`DecorationSink`'s existing `priority: i32`, not mark order.

### Return-type rule

Stated once so it is not re-litigated per method:

- **`MarkId`** — returned by creation; taken as the argument by anything addressing one mark.
  The only thing a plugin stores.
- **`Mark`, owned** — returned by anything reading *positions*. Owned because leaking a borrow
  into tree storage freezes the layout, and layout freedom is what makes the structure
  replaceable.
- **`&P` / `&mut P`** — payload access only.

### MarkStore

```rust
pub struct MarkStore {
    trees: HashMap<TypeId, NamespaceEntry>,
    by_ns: Vec<TypeId>,   // NamespaceId -> TypeId, index 0 unused
}

struct NamespaceEntry {
    id: NamespaceId,
    name: &'static str,
    tree: Box<dyn AnyMarkTree>,
}

/// Payload-erased operations — everything the store performs without naming `P`.
/// One vtable per namespace, never per mark.
trait AnyMarkTree: Send + Sync {
    fn apply(&mut self, changes: &ChangeSet, salvage: &mut Vec<SalvageEntry>);
    fn restore(&mut self, entries: &[SalvageEntry]);
    fn get(&self, id: MarkId) -> Option<Mark>;
    fn len(&self) -> usize;
    fn as_any_mut(&mut self) -> &mut dyn Any;
}

impl MarkStore {
    pub fn get<N: MarkNamespace>(&self) -> Option<&MarkTree<N::Payload>>;
    pub fn get_mut<N: MarkNamespace>(&mut self) -> &mut MarkTree<N::Payload>;  // creates on first use
    pub fn drop_namespace<N: MarkNamespace>(&mut self) -> bool;

    /// Resolve an id without naming its namespace — the id carries it. Yields *where*,
    /// never *what*: the payload cannot be typed without the namespace. Returns `None`
    /// for an id minted by another buffer, since `seq` is process-global.
    pub fn resolve(&self, id: MarkId) -> Option<Mark>;

    /// Attribution and caps: (id, name, mark count).
    pub fn namespaces(&self) -> impl Iterator<Item = (NamespaceId, &'static str, usize)>;

    /// Drop every mark. Required on any rope replacement that does not route through
    /// a transaction — see Integration.
    pub(crate) fn clear_all(&mut self);

    pub(crate) fn apply(&mut self, changes: &ChangeSet) -> Vec<SalvageEntry>;
    pub(crate) fn restore(&mut self, salvage: &[SalvageEntry]);
}
```

`get_mut::<N>()` downcasts through `as_any_mut`; the erased trait carries exactly the four
operations the store needs without `P` — splice, restore, position lookup, count.

`resolve` exists for **cross-plugin anchoring**: a UI plugin pins a popup to a diagnostic owned
by the language-server plugin, holding only the `MarkId`, without taking a crate dependency to
name the namespace type. Listings and a future mark-walking renderer use `namespaces()` and
iteration instead.

One tree per namespace, not one tree with a namespace column. The dominant language-server write
is wholesale replacement, which becomes `clear` + bulk-load rather than a filtered scan; a
misbehaving plugin cannot corrupt another's marks; and merging a handful of sorted iterators at
render time is trivial.

---

## Undo restoration

### The salvage set is broader than "destroyed"

Nvim's wording — *"if text around the mark was deleted and then restored by undo"* — is doing
real work. A mark at 50, with chars 40–60 deleted, collapses to 40 and **survives**. Splicing 40
back through the inverse insertion lands it at 40 or 60 depending on gravity, never 50. The
position was destroyed even though the mark was not.

So the salvage set is **every `undo_restore` mark that touches a deleted span**, not only
those removed — touching inclusively, since an endpoint sitting exactly on the span's start or
end still moves depending on gravity. Salvaging a mark whose position happened to survive costs
a no-op relocate, so the predicate deliberately over-approximates and is the same closed-interval
test that collects the marks to remap. That set is a subset of the `k` the splice already visits (the
splice also visits marks in insert-only regions, which need no salvage), so salvage costs no
extra traversal.

### Payload never moves

A salvaged mark is never removed from the tree. Check the collapse matrix: every row that removes
the mark is `undo_restore: false`, which is not salvaged. Removal is only ever the fallback for
having opted out of recovery — "hidden but recoverable" is what `invalidate` already means.

Therefore salvage carries no payload, is not generic, and is flat data:

```rust
/// Pre-edit position of a mark whose mapping through an edit was lossy.
#[derive(Debug, Clone, Copy)]
pub struct SalvageEntry {
    id: MarkId,
    range: Range,
    /// The mark's generation when captured. Restore skips an entry whose generation
    /// no longer matches, so an explicit `relocate` between the edit and the undo is
    /// not silently clobbered.
    generation: u32,
}
```

No `Box<dyn _>`, no type erasure, and `History` stays free of generics and trait objects.

### Salvage is two-sided

Undo is itself an edit: it applies the inversion, whose deletions destroy mark positions exactly
as a forward edit does. A one-sided design loses them.

Concretely — revision R with transaction T (insert) and inversion T⁻¹ (delete). A plugin creates
mark M *inside* the text T inserted. R's forward salvage is empty (T deleted nothing). Undo
applies T⁻¹, collapsing M. Redo re-applies T, and with nothing recorded, M stays collapsed
forever. That is the failure `undo_restore` exists to prevent, on the redo side.

So a revision carries both directions, mirroring the shape `Editor::selection_history` already
uses for selections (`editor.rs:67`):

```rust
#[derive(Debug, Clone, Default)]
pub struct RevisionSalvage {
    /// Captured applying the forward transaction; replayed on undo.
    undo: Vec<SalvageEntry>,
    /// Captured applying the inversion; replayed on redo.
    redo: Vec<SalvageEntry>,
}
```

This removes an argument the earlier draft made — that salvage is unlike selections because it is
one-sided. It is not. The reason salvage belongs on the revision rather than beside
`selection_history` is solely scope: selections are per-view, marks are per-buffer.

### Where it lives

On the revision, in `History` (`history.rs:62`). `History`'s own doc comment settles the scope
question:

> View-local state such as selections is intentionally not stored here; callers that need cursor
> restoration must track it outside the shared buffer history.

```rust
struct Revision {
    parent: RevisionId,
    last_child: Option<RevisionId>,
    transaction: Transaction,
    inversion: Transaction,
    timestamp: Instant,
    mark_salvage: RevisionSalvage,
}
```

### Ordering

Splice first, then restore. That order is forced and it is what makes this simple: the inversion
is exact, so after it the document is identical to pre-edit and the stored coordinates are valid
verbatim with no remapping.

Restore is `relocate(id, range)` for every entry whose generation still matches, additionally
clearing `INVALID`. That revalidation is why restore is a `pub(crate)` path on `AnyMarkTree` and
not the public `relocate`, which never touches flags — a public method that silently revalidated
would be surprising.

There is no `insert_with_id`. It is not needed, and its absence closes an id-forging hole in a
public API.

Three edges fall out correctly:

- A plugin **removed** the mark between edit and undo: `relocate` returns false, skip.
- A plugin **repositioned** the mark between edit and undo: generations differ, skip. Its
  explicit placement wins.
- The namespace was dropped: no tree, skip.

Redo is symmetric, not free: it re-applies the forward transaction through the same `apply`,
capturing into the revision's `undo` slot, and replays the `redo` slot.

### Coalescing

The earlier draft proposed asserting that coalesced revisions never carry salvage *because* the
forward transaction has no deletes. That reasoning is incomplete — an insert-only transaction has
a **delete** inversion, so the redo-side slot is exactly where a coalesced revision would collect
entries.

The assertion still holds, for a different reason. `try_coalesce` (`history.rs:163-168`) requires
both the existing revision's transaction and the incoming one to satisfy `has_no_deletes()`, so
the undo slot is empty; and it refuses any revision with `last_child.is_some()`, so a revision
that has been undone can never be coalesced into, so the redo slot has never been populated.
**Assert both slots empty on the coalescing path**, not merely the undo slot, and state the
`last_child` dependency — it is what makes the redo half true.

(The earlier draft cited `editor.rs:170` for this gate. That line is `coalesce_intent`, a request;
the authoritative gate is inside `try_coalesce`.)

### What salvage does and does not buy

Salvage pays for breakpoints, bookmarks, and tabstops. It is largely inert for the forcing use
case: `replace_all` mints fresh ids on every republish, so after a diagnostic refresh an undo's
`relocate` finds nothing and skips. Worth stating plainly, since salvage is a third of this
document and the LSP reader will otherwise expect it to apply to them.

### Cap

Per revision, a fixed constant; past it, drop that revision's salvage entirely. Degradation, not
blowup. Note the aggregate bound is `cap × revision_count`, not `cap` — `History::revisions` is a
`Vec` that never shrinks, so this folds into whatever revision-count bound eventually lands
rather than being self-limiting. Not an `EditorConfig` knob.

---

## Integration

**`Buffer`** (`buffer/core.rs:85`) gains `pub marks: MarkStore`. Marks are per-buffer because
they track text; views share them. `Buffer` lives in `Arc<RwLock<Buffer>>`, so `MarkStore` and
every `Payload` must be `Send + Sync`; the splice runs under the existing write guard.

**`apply_txn_to_buffer`** (`editor.rs:259`) splices in the same `&mut Buffer` borrow as the rope
mutation — specifically **after** the `if !txn.apply(&mut buffer.rope) { return false; }` guard
(`editor.rs:272`), not beside the `generate_input_edits` call above it. That call is deliberately
pre-apply because it needs the old rope; splicing there would move marks before the rope changed
and would corrupt them on the failure path. Not via the `EditedBuffer` event either — that is
queued, and a plugin must never observe a rope and a mark set that disagree.

> **Invariant.** There is no point in time at which `buffer.rope` and `buffer.marks` disagree.
>
> **Corollary.** Every rope mutation must route through `apply_txn_to_buffer`.

That corollary is **violated by existing code**. `Buffer::refresh_from_disk` (`buffer/core.rs:439`)
assigns `self.rope = rope` wholesale, bypassing transactions entirely — it already leaves
`history` stale, a pre-existing bug. Marks would then point into a document that no longer exists,
possibly past `len_chars()`, and the next splice would feed out-of-range positions to
`update_positions`, which panics unconditionally (`transaction.rs:502`). **`refresh_from_disk`
must call `MarkStore::clear_all`**, and the same applies to any future wholesale rope
replacement. `History::earlier`/`later`/`jump_to` are `pub` and apply arbitrary transaction
sequences; they have no callers outside `history.rs` today, but wiring one up without routing
through the splice would desync marks the same way.

`apply_prepared_edit`, `undo` and `redo` thread `RevisionSalvage` to and from the revision,
mirroring the existing `selection_history` threading.

This design does **not** have the bug class that was TODO.md item 10 (a second `Editor` on one
buffer never got its selection remapped; fixed by the runner following edits). Marks are per-buffer and spliced under the single write guard,
so every view sees one consistent set — unlike selections, which are per-view and remapped only
for the acting editor.

**`DecorationContext`** (`decoration.rs:51`) gains `marks: &'a MarkStore`. The borrow fits: the
call site already takes `buffer: &Buffer` and builds `buffer_ext: buffer.extensions()`
(`document/mod.rs:178`), so `marks: &buffer.marks` is the same lifetime.

Decorations stay pull-based. Marks do not supplant that seam in this workstream; the associated
`Payload` type is what keeps that option open later.

---

## Known gaps, stated rather than solved

Per `plans/decorations.md`'s rule — a primitive earns public surface only when a real consumer
proves its shape — these are named with an evolution path rather than built speculatively:

- **No invalidation events.** When the `invalidate:true, undo_restore:false` row removes a mark,
  the plugin's `MarkId` goes silently dead and `get` returns `None` with no way to distinguish
  "collapsed away" from "never existed". Discovery is **poll-only** in this cut. The evolution
  path is a per-namespace `MarkInvalidated`/`MarkRemoved` event fired from the same synchronous
  splice point; it waits for a consumer that needs it.
- **No persistence.** Marks do not survive a session. Restoring bookmarks across restarts needs a
  namespace-level serialization hook that does not exist here.

---

## Costs

| op | complexity |
|---|---|
| `insert` / `remove` / `relocate` | O(log n) |
| `extend` | O(m log n) — m separate descents |
| `replace_all` | O(m log m) — the sort dominates the bulk build |
| `apply` (splice) | O(log n + k·\|ops\|) — see below |
| `overlapping` / `at` | O(log n + out) |
| `get` / `payload` | O(1) payload, O(log n) position |
| `next_from` / `prev_from` | O(log n) |

---

### Known gaps

Two costs the splice pays that the table above makes explicit, both deliberate and both
cheap to remove when a profile says so.

**Mapping re-walks the changeset per endpoint.** Each touched mark calls `ChangeSet::map_pos`
twice, and each call is a full `update_positions` walk — so `k·|ops|`, not `k`.
`update_positions` exists to map a *sorted batch* in `O(N+M)`; using it that way means
collecting `touched` in sorted order and feeding starts and ends as two passes. Worth doing
before a namespace holds tens of thousands of marks; not worth entangling with the
correctness work that established the mapping.

**The oracle test is one layer, not two.** `splice_agrees_with_mapping_every_mark_directly`
compares the tree's output against `map_range`, which is what `apply` calls — so it is a real
check of the shift walk and the touched set, and no check at all of normalization. The two
hand-written normalization cases in `mark/mod.rs` cover that instead. Restoring the second
layer means mapping endpoints through `update_positions` directly and asserting the
normalization rules independently.

Also unenforced: interior nodes with a single child are never collapsed (only the root is),
so depth tracks the tree's historical maximum rather than its current size; and every query
materializes a `Vec` behind its `impl Iterator` signature, which the per-frame render path
will eventually notice.

## Testing

**The oracle.** `ChangeSet::update_positions` (`transaction.rs:389`) already implements the
endpoint mapping the splice must perform. The contract, with the deviation made explicit:

> For any changeset and any mark set, `MarkTree::apply` must agree position-for-position with
> `update_positions` **followed by the normalization rules**, over the same positions and
> `Assoc`s.

The normalization is not a detail to fold in silently — as traced above, raw agreement with the
oracle is what *produces* inverted ranges. Property-test the two layers separately: raw endpoint
agreement against `update_positions`, and normalization against its own rules.

Write this before the tree. Neovim had no such oracle, which is why `marktree.c` carries ~320
lines of debug scaffolding (`marktree_check`, `marktree_check_intersections`,
`mt_recurse_nodes_compare`, dotfile graph output). One property test replaces all of it.

Note `update_positions` panics on out-of-range positions (`transaction.rs:502`) and degrades to
O(NM) on unsorted input — feeding interleaved starts and ends of many ranges through it hits
that. It is an oracle, not an implementation strategy.

**Structural invariants**, as a `#[cfg(test)]` check run after every mutation: the id→location
index agrees with the tree; `max_end` is exact at every node; `start <= end` on every mark; no
node exceeds capacity; the free list holds no duplicate index; and the one the shift walk rests
on — adjacent children *partition* starts, so the greatest start in one subtree is at most the
next child's `min_start`. Ordering by start is guaranteed; marks sharing a start come in an
unspecified order, since re-attaching an existing mark routes by position alone.

Random coverage must plant mark endpoints **on edit boundaries** and cross that with non-default
gravity. Uniformly random positions never generate the coincidence, which is how a salvage
predicate that used strict inequalities passed for a while.

**Salvage round-trip**, both directions. Random edits with deletions, then undo: every
`undo_restore` mark returns to its exact pre-edit range. Then redo: every mark destroyed by the
inversion returns. Seeded RNG, per the repo's testing guidance.

---

## Risks

**The id→location index is the tax.** `remove(id)` and `get(id)` need it, and every split, merge,
and rotation must fix it up for every key moved — Neovim's `id2node` plus the `refkey` calls
threaded through `split_node`. This is where the bugs will be, and why it gets its own structural
invariant check.

**Relative-key rebasing.** Every key moved between nodes must have its delta rebased against the
new parent. Interwoven with rebalancing, which is why those functions are 80–90 lines each in
`marktree.c` rather than 40.

**Silent failure mode.** A splice bug yields a wrong *position*, not a crash. Nothing catches it
but the oracle, which is the argument for writing the oracle first.

**Not a 30-minute job.** ~700–900 lines of Rust including the property test.

---

## Implementation notes

Three things the code settled that the design above did not specify.

**Stored positions are signed (`i64`).** Absolute positions never are, but a subtree shifted
right holds marks whose position *relative to it* is negative. Requiring unsigned storage would
mean rebasing a whole subtree on every insert that lands left of its base.

**Deletion detaches but does not merge.** Removing the last mark from a node unlinks it (and
collapses a root that stops branching), but underfull nodes are never merged or rotated. That
drops the fiddliest third of a B-tree; the bulk-delete paths (`clear`, `replace_all`) rebuild,
so merging would buy little.

**Salvage is captured for the whole changeset before any edit is applied**, once per mark. It
cannot be captured per edit: `apply` shifts right to left, so a mark spanning two edits would be
recorded a second time in intermediate coordinates and undo would restore it to the wrong place.
This was caught by the round-trip property test.

**Mapping is not reimplemented.** The splice decomposes a changeset only to walk the *shifts*;
the positions themselves go through `ChangeSet::map_pos`, and the decomposition is the existing
`ChangeSet::changes_iter` (`transaction.rs:752`), which already fuses Insert+Delete into a
replacement exactly as `update_positions` reads it. The only mapping logic that is ours is
`map_range`'s ten lines of normalization. That removes the lockstep-divergence hazard this plan
warned about — there is no second copy of the arithmetic to drift.

One consequence: the splice now panics, like the oracle, when a mark is out of range for the
changeset. That is the right contract — it is the rope-and-marks-agree invariant failing loudly
— and it is what `refresh_from_disk` would hit today without the `clear_all` above.

**`MarkId` carries no namespace tag.** A plain process-global counter; `MarkStore::resolve`
scans the handful of namespaces instead. Packing bought one hash lookup and cost a `NonZeroU64`
invariant coupling namespace allocation to id validity, plus an exhaustion bound.

Payloads live in an `AHashMap` keyed by `MarkId` rather than a slotmap — same properties for
this use, no new dependency.

---

## Sequencing

1. **Done.** `keydo_core/src/mark/` — types, tree, splice, normalization, salvage, property
   tests. No integration; the splice and salvage entry points are `pub(crate)` and currently
   warn as dead code until step 2 wires them.
2. **Done.** `Buffer::marks`, the synchronous splice inside `apply_txn_to_buffer`, two-sided
   salvage on `Revision` threaded through `apply_prepared_edit`/`undo`/`redo`, `clear_all` in
   `refresh_from_disk`, `marks` on `DecorationContext`, and `MarkNamespace::defaults` reaching
   `insert` via `MarkStore::get_mut`.
3. **Port `keydo_git`'s diff decoration onto marks.** It is the
   only `DecorationProvider` in the repo and its hunks are exactly the unremapped-absolute-range
   bug this primitive exists to fix, so it exercises the public API against a real payload before
   any LSP work — rather than shipping a public plugin surface with no consumer.
4. `ChangeLog` + `changes_since` (the sibling workstream above) — needed before any async
   language-server result can land correctly.
5. A sink gains inline range highlights and inline virtual text, since `line_highlight` alone
   cannot draw a squiggle or an inlay hint. Inline virtual text has since landed as
   `LayoutSink::inline_text`; range highlights have not. Dependent work, not marktree work, but
   language-server integration is blocked on it too.
6. Language-server client consuming 1–5.
