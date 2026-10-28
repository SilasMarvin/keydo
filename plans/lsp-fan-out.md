# Ask every language server, merge the answers

Status: done. LSP-WORKLIST item 18.

## Decision

A question that only reads (goto definition, references, document symbols, code actions, hover,
completion) goes to every server attached to the file that offers the feature, and the answers are
merged into one result. Anything that edits (rename, format) still goes to the first server that
offers it, since two servers' edits cannot be combined. Signature help stays with one server: two
signatures for one call is noise, and Helix does the same.

Three features already ask every server and are left alone: inlay hints, pulled diagnostics and
workspace symbols (`inlay.rs:125`, `diagnostic/mod.rs:454`, `symbol.rs:620`). Their in-flight tables
stay as they are.

## What exists today

- `LspPlugin::ask` (`lib.rs:579`) picks the first server in the file's configured list that offers
  the feature, records `in_flight[(server, feature, window)] = id`, cancels that key's previous
  request, and wraps the feature's reply closure. Failures go to `report_failure` (`lib.rs:659`),
  which is silent on `Cancelled` and `Disconnected`, warns on "busy" and toasts the rest.
- Every request's reply runs exactly once: with the answer, or with `Cancelled` when superseded
  (`session.rs:267`), or `Disconnected` when the server dies (`session.rs:279`) or had already gone
  (`servers/mod.rs:334`, synchronously, inside the call). Cancelling a request whose answer already
  arrived does nothing, since its reply has already run.
- Replies run on the server's session task, not the main loop, so every closure only dispatches an
  event.
- Only completion checks that an answer is still the current one (`take_answer`,
  `completion.rs:560`). Hover, goto, references, symbols and code actions act on whatever arrives.
- Several features toast from inside the reply closure: "No definition found", "No references
  found", "Nothing in this file the server can name" (`symbol.rs:564`), "No code actions here"
  (`code_action.rs:489`).
- Positions are UTF-16 for every server; no encoding is negotiated (`wire/position.rs`). Merging
  needs no per-server conversion. If negotiation is ever added, each answer converts with its own
  server's encoding before it is merged, as Helix does.

## The gatherer

`ask` becomes `ask_all`. It sends the request to every attached server that offers the feature and
collects the answers into one `Gathered<T>`:

```rust
pub(crate) struct Gathered<T> {
    pub id: u64,                                // this gather, for the currency check
    pub answers: Vec<(ServerKey, T)>,           // in the file's configured server order
    pub failures: Vec<(ServerKey, RequestFailed)>,
    pub starting: Option<ServerKey>,            // attached, not asked: it has not said what it does
}
```

- The feature passes `read(&ServerKey, Value) -> T`, run on the session task as reply closures are
  today, and `done(Gathered<T>)`, which dispatches the feature's event. Toasts move out of the reply
  closures into the event handlers, after merging and after the currency check.
- The replies share an `Arc<Mutex<Pending<T>>>` with the answers so far and a count of servers still
  out. `ask_all` decides the servers and sets the count to N before sending anything, and holds no
  lock while it sends: a server that has already gone replies synchronously inside the send. Each
  reply, success or failure, records itself and decrements the count; the one that reaches zero
  calls `done`. `read` runs before the lock is taken, so the lock only guards the bookkeeping.
- A new ask by the same window for the same feature supersedes the whole gather: every server's
  previous request is cancelled, as `ask` does per server today. It does so first, before anything
  that can fail (no selection, a file no server watches, no server offering the feature), so a
  question that cannot be asked still takes back the last one. The superseded gather still
  finishes (with `Cancelled`, or with answers that were already in) and dispatches; the handler
  drops the event unless its id is still `gathers[(feature, window)]`. That check is the real guard,
  and it gives hover, goto, references, symbols and code actions the currency check they lack
  today. `on_window_closed` clears the window's `gathers`, so a gather cancelled by a closing
  window is dropped too.
- Goto has its own `DefinitionResolved`; with several targets it opens the references picker
  through the shared `offer_locations`.
- What the user is told:
  - Any server answered with something: the merged result; failures are logged.
  - Nothing to show and an attached server is still starting (no capabilities yet, so it was not
    asked): "X is still starting", from `why_not`.
  - Nothing to show and a server failed: that failure, through `report_failure`'s rules (silent on
    `Cancelled` and `Disconnected`, "busy" for retryable ones).
  - Otherwise: the feature's "nothing found" message.
- There is no timeout. A server that never answers holds the result, as it does today with one
  server. The next ask, closing the window, or the server exiting all release it. A reply lost
  without being called (a session that panicked, a request that reached a session as it ended)
  answers `Disconnected` when it is dropped, so it cannot hold the result either.
- `answers` is in the file's configured server order, not arrival order, so a merged result is the
  same every time.

Completion does not use the gatherer: `ask_each` sends to every chosen server and hands each reply
over as it arrives (below). Signature help asks the one server it picked with `ask_one`.

## Per feature

### Goto definition (`goto.rs:116`)
Join every server's targets, removing duplicates on `(path, line)`. Two servers naming the same
symbol can differ in column (a `Location` gives the range start, a `LocationLink` the selection
start), so full equality would miss them. The decision moves from the reply closure into the
handler: none is "No definition found", one jumps, several open the picker. Helix does not
deduplicate, and two servers then give a picker of identical rows.

### References (`references.rs:268`) and document symbols (`symbol.rs:530`)
Join, remove duplicates, then park once. Today each answer parks and opens its own picker, so two
servers would open two. References are duplicates on path and position. References group by file in
the order files are first mentioned (`ordered()`, `references.rs:146`); merged, the first server's
files come first, then new ones from the next.

A symbol is a duplicate of one an earlier server named when the names match and the lines the two
declarations span overlap. Position is not enough: a tree answer (`DocumentSymbol`) places a symbol
at its name, a flat one (`SymbolInformation`) at the start of its declaration, which can be an
attribute or doc comment lines above. Only earlier servers count, since one server naming a thing
twice means two things (`mod parse { fn parse }`). The merged symbols are sorted into file order.

### Code actions (`code_action.rs:457`)
- The server moves from the batch onto each offer: `ParkedActions.attached` goes, and each `Offered`
  carries the `ServerKey` that sent it. `can_do`, `apply_code_action`, resolve and `perform` read
  the offer's own server. `Resolution` and `PendingCommand` already carry a server.
- The merged list is sorted in the handler before it is parked, since the picker's `Choice.index`
  indexes the parked list (`code_action.rs:561`). The sort follows Helix's numbers: quickfix first,
  then `refactor.extract`, `.inline`, `.rewrite`, `.move`, `.surround`, then plain `refactor` and
  every `source` action tied in one category, then anything else; within a category, actions that
  fix a diagnostic, then `isPreferred` ones, first. A bare `Command` has no kind and ties with an
action that gave none, as in Helix.
  Ties keep configured server order, and each server's own order within it.
- Two servers can offer the same title ("Organize imports"). Both stay; when the offers come from
  more than one server, each row shows its server's name.
- `context.diagnostics` keeps sending every diagnostic in the range to every server, as Helix does
  (`code_actions_for_range` filters by range only).

### Hover (`hover.rs:313`)
Show the first server in configured order that answered with content; a server that answered with
nothing but whitespace is passed over. Stacking two servers' text
under a 12-line panel mostly cuts the second one off, and Helix instead cycles between servers with
Alt-n and Alt-p, which needs keys on a panel that has none. Item 21 (a scrollable hover overlay)
adds keys and cycling.

### Completion (`completion.rs`)
Completion is asked on every keystroke, so waiting for the slowest server would delay every list.
It keeps a bucket per server instead, updated as each answers, the way inlay hints keep marks per
server.

- Each `Item` records the server that sent it.
- `CompletionPanel` holds one bucket per server: its items unfiltered and the `Asked` (buffer and
  version) they were measured against. The name start is held once on the panel, shared by every
  bucket. An answer replaces only its own server's bucket; an empty answer removes it. An answer
  about a different name start drops every bucket, so after a `.` offers about the word before it
  do not show.
- Each server's items are kept in its `sortText` order (the label when it sends none), which is
  its ranking. Every answer re-runs `matching`, a nucleo fuzzy match, over all buckets against the
  current prefix, and the merged order is Helix's: weak matches (scored at or below Helix's cut)
  last, then the server's `preselect` pick, then configured server order, then score, then the
  server's own order. A strong match from the second server is not buried under weak ones from
  the first.
- When the merged rows are empty, the panel removes itself in its `settle`, without withdrawing the
  other servers' requests: an empty panel would still be an overlay that takes Enter and Tab. A
  first answer with no rows mounts nothing, and a later non-empty answer mounts the list through its
  own anchor. A refresh (a deletion while the list is up) carries the anchor too, for the same
  reason. The existing close (`close_completion`, which withdraws) stays for Esc, accept and the
  cursor leaving the name.
- A server's completion failure dispatches an empty answer for that server and is logged, not
  toasted. It clears that server's in-flight entry through `take_answer` as an answer does. Today a
  failing server toasts on every keystroke.
- Before each ask, every completion request of that window is withdrawn, not only those to the
  servers about to be asked, so a server skipped this keystroke has no old request left to land.
- Rows can move when a second server's answer lands after the first was shown. The selection
  follows its row while that server's answer stands, and its server and label once the answer is
  replaced, not its position. Helix instead collects for 100 ms after
  the first answer; that can be added if the movement bothers anyone.
- Accept uses the chosen item's own bucket's `Asked`, so a range measured one keystroke ago is not
  trusted as fresh. Import resolve goes to the item's own server.

### Trigger characters (completion and signature help)
A keystroke that is a trigger character asks only the servers that list it; a name character asks
every server that completes. Today the trigger check is a union over servers but the request goes
to the first, so a `.` that only the second server lists is asked of the first.

### Signature help (`signature.rs:176`)
Stays on one server: the first whose trigger characters include the typed one. That server is
recorded per window when the panel opens, and the follow-up asks on later keystrokes (which carry no
trigger character, `signature.rs:190`) go to it. While the panel is up, a trigger the recorded
server lists also goes to it; only a trigger it does not list moves to the first server that does.
The recorded server counts only while the panel is showing a signature for the edited buffer and
the server serves that buffer: the record outlives a panel that closed itself (Esc, another buffer
in the window). The answer gains a request-id check on top of the panel's existing `still_wanted`
(`signature.rs:604`).

## Not changing

- Rename and format: first server that offers it.
- Inlay hints, diagnostics, workspace symbols: already every server.
- The separate in-flight tables for hints, diagnostics and workspace symbols. They are keyed
  differently for real reasons (per buffer, per search).
- Per-language `only-features` / `except-features` configuration, as Helix has, is a separate item if
  wanted.

## Order of work

Each step builds, passes tests and works on its own.

1. Trigger characters for completion and signature help, with signature help's recorded server and
   request-id check. Independent of the rest, and a bug fix on its own.
2. `ask_all` and `Gathered`, with goto definition as the first user. Fix the comments at
   `goto.rs:114` and `code_action.rs:453`, which already claim every server is asked.
3. References and document symbols.
4. Code actions: server per offer, the sort, the server column.
5. Hover.
6. Completion buckets, asked through `ask_each`. `ask` then remains only for signature help and
   becomes `ask_one`, which takes the server to ask.

## Tests

The harness fakes servers with `plugin.servers.connect(key)` and answers a request by calling its
`reply` (`lib.rs` `ask_tests`).

- Tests that pin today's behaviour and are rewritten, not deleted:
  `one_server_answers_a_feature_two_of_them_offer`, `a_request_the_server_refused_is_reported`,
  `only_the_outstanding_question_is_answered_and_only_once`,
  `asking_again_takes_back_the_question_it_replaces`,
  `a_closing_window_takes_back_what_it_was_waiting_on` (`lib.rs:1318–1470`).
- Gatherer: both servers are asked; answers are merged in configured order whichever arrives first;
  one failing still delivers the other; a server that has already gone does not end the gather
  early; nothing found with a failure reports the failure, and with a starting server says so;
  re-asking cancels both, and the superseded gather's event is dropped; closing the window drops it.
- Goto: the same line from two servers jumps; two different places open the picker.
- Code actions: an action from the second server resolves and runs its command on the second server;
  the merged list is sorted by kind, with a bare command level with an action of no kind.
- Completion: an empty answer from one server leaves the other's items; a later answer replaces only
  its own bucket; a bucket from an older name start is not shown; a strong match from the second
  server sorts above a weak one from the first; all buckets empty removes the panel but leaves the
  other server's request out, and its answer mounts the list; a failing server does not toast.
- Trigger characters: one only the second server lists asks only the second, for completion and for
  signature help, and signature help's follow-up keystrokes go to that same server.
