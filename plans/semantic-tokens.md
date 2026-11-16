# Semantic tokens

Status: done.

## Decision

A language server's semantic tokens are merged into syntax highlighting, not painted over it. Each
token type carries a merge policy. A broad claim (`keyword`, `variable`, `function`, `modifier`)
refines: it replaces tree-sitter's style only where tree-sitter's capture is not the same scope or
one beneath it. A definite claim (`struct`, `parameter`, `enumMember`, ...) replaces: the server
knows what the name is, and tree-sitter's guess from capitalisation does not get to win because it
is more specific. Tokens are held in marks that move with edits, and a word typed at
either end of a token joins it, so a word being typed keeps one colour until the next answer.

Requests are `textDocument/semanticTokens/full`, and `full/delta` where the server offers it, sent
when editing settles, as inlay hints are. One server colours a buffer: the first in the language's
list that offers semantic tokens. On by default; there is no setting.

## What the servers actually send

Measured against `lake serve` (Lean 4.35) and rust-analyzer, both probed with a script that
performs the handshake and asks for the whole file.

**Lean** offers `{full: true, range: true}`, no delta, UTF-16 positions. Its legend is the 22
standard types plus `leanSorryLike`, and the 10 standard modifiers, of which it sends none. It
tokens keywords — including tactics (`simp`, `omega`), do-notation (`for`, `in`, `return`) and
`s!` — local variables, and structure fields as `property`. It never tokens functions, types,
comments, literals or operators. A `full` request is held until the file has elaborated: asked at
open, it answered when `$/lean/fileProgress` reported nothing left (0.7 s on a 33-line file). A
file that fails to elaborate past line 1 answers with what it has (one token). Lean does not send
`workspace/semanticTokens/refresh`, even when the client supports it.

**rust-analyzer** offers `{full: {delta: true}, range: true}`. Its legend adds 37 custom types
(`builtinType`, `selfKeyword`, `lifetime`, `formatSpecifier`, punctuation kinds…) and 23
modifiers. Told nothing, it tokens everything: comments (`comment+documentation` over whole doc
comments), every punctuation character, every keyword as plain `keyword`. Told
`augmentsSyntaxTokens: true`, which keydo sends, it leaves most of that to the client (289 tokens
fall to 107 on `settle.rs`). It answers every `full/delta` with full `data`, because it drops its
cached result whenever it sends `workspace/semanticTokens/refresh`, which it does after each
change. Its `defaultLibrary` modifier covers all of std, so it is not a "builtin" signal.

The two are opposite cases, and each breaks a naive design:

- Painting tokens over syntax (`DecorationSink::range_highlight`, which patches) leaves syntax
  modifiers behind: a bold tree-sitter `keyword` under a server `function` draws bold.
- Replacing syntax wholesale flattens rust-analyzer's `keyword` over tree-sitter's
  `keyword.control.import` / `keyword.storage.type`, and its `comment` over the Markdown injected
  into doc comments. Both are regressions in a language that highlights well today.
- Lean leaves functions and types to tree-sitter entirely, so anything that drops tree-sitter
  where tokens exist must still keep it where they do not.

## The merge rule

At each character, let `S` be the theme scope of the innermost tree-sitter highlight (or none)
and `T` the token's scope name as the provider gave it (or none).

- No `T`: draw `S`'s style, as today.
- `T` and `S` is `T` or beneath it (`S` = `keyword.control.import`, `T` = `keyword`): draw `S`.
  The server agrees and tree-sitter is more precise.
- Otherwise: draw `T`, resolved through the theme by prefix, alone over the base text style,
  discarding every syntax highlight there. A `T` the theme cannot resolve draws `S`.

So rust-analyzer's `parameter` refines tree-sitter's `variable`, its `keyword` leaves
`keyword.control.import` alone, and Lean's `keyword` over an identifier tree-sitter called
`variable` wins. `T` is compared unresolved: in a theme with only `type`, a server's
`type.enum.variant` still overrides tree-sitter's `type.builtin`, which it contradicts.

Token types where tree-sitter is as good or better are not mapped at all (see the table), so they
never reach the rule: comments, strings, numbers, regexps, operators and punctuation.

## Edits between answers

Each token is a mark with `start_assoc: BeforeWord`, `end_assoc: AfterWord`, `invalidate: true`,
`undo_restore: false` (the next answer replaces them; restoring 30k ranges through history buys
nothing). Word characters are `char_is_word`'s: a Lean `'` or `?` typed at the end of `h` is not
taken in, and draws as tree-sitter has it, which for an identifier is the same colour.

Two tokens with no gap both grow over a word character typed between them and then overlap; the
later in the answer wins, consistently, until the next answer.

- Typing a word character at either end, or inside, grows the token: `foo` → `foob` stays one
  colour. VSCode does the same.
- Typing anything else at an end leaves the token as it was: a space after `foo` is not `foo`.
- Deleting a token entirely hides it.

An answer is dropped if the buffer changed since it was asked (`mutation_epoch`, as inlay hints
do), because its positions describe text that no longer exists. That edit made the buffer stale,
so a fresh question is already due; the marks already on screen keep
the old answer, moved through the edits, until the next one lands. Lean holds the request until it
has re-elaborated, so a burst of typing gets one answer after the last keystroke rather than one
per keystroke.

## Core: scope ids and scope highlights

`keydo_core::syntax::scope::ScopeId` interns a scope name once per process. Grammar captures are
configured to the id of their exact capture name, once per language, so a highlight says what the
grammar captured whatever theme is in use. The theme resolves an id to the style of the nearest
scope it defines, cached per id; switching themes no longer reconfigures grammars.

`keydo_core::tui::widget::document::decoration`:

- `DecorationSink::scope_highlight(range, scope: ScopeId, merge: ScopeMerge, priority)` names
  what a char range is. `ScopeMerge::Refine` keeps the syntax highlight where its capture is the
  scope or beneath it; `ScopeMerge::Replace` always draws the scope. A scope the theme does not
  style leaves the syntax highlight be.
- Lowering flattens them into disjoint sorted segments; the highest priority wins an overlap, the
  later item a tie. There is no patching, since a segment is one scope, and a refining winner that
  gives way shows the syntax highlight, never a lower scope highlight beneath it.
- `LoweredDecorations::scope_highlights()` returns a cursor like `RangeStyleCursor`.

`highlight.rs`: `SyntaxHighlighter` keeps the innermost active capture's `ScopeId` alongside the
folded style. `mod.rs::render_text` hands both to the cursor for each grapheme; where the scope
highlight wins, the grapheme's syntax style is `text_style.patch(theme style of the scope)`.
Decorations and selection still patch on top, so diagnostics and selections are unchanged.

This is a general seam: any plugin with better knowledge of what a range is can name it.

## keydo_lsp: `semantic/`

**Capabilities.** The client sends `textDocument.semanticTokens` with `dynamicRegistration:
false`, `requests: {full: {delta: true}, range: true}`, `formats: [relative]`, the token types
and modifiers its rules name, `overlappingTokenSupport: false`, `multilineTokenSupport: false`,
`serverCancelSupport: true`, `augmentsSyntaxTokens: true`; and
`workspace.semanticTokens.refreshSupport: true`. `wire::capabilities` reads a server's
`semanticTokensProvider` into its raw legend and how to ask: `full`, with `delta` or not, or
`range` over the whole document when it offers nothing else. The plugin reads that legend through
the server's configured rules when it learns the capabilities. A new `Feature::SemanticTokens`.

**When to ask.** A buffer becomes stale when it is opened on a server, edited, or the server sends
`workspace/semanticTokens/refresh` or becomes ready; stale buffers are asked at settle, as
`pull_due_hints` does, but only once the servers hold the buffer's text: an edit not yet sent
leaves the buffer stale for the settle after it is. Per buffer, one `TokenState` holds the owning server, the request in flight (cancelled by the
next), the owner's last answer for delta, and the version last retried. A failure leaves the
marks as they are. One the server says is worth asking again (`ContentModified`, `ServerCancelled`,
as `worth_asking_again` reads them) makes the buffer stale again if its text has not changed,
once per text version, so another file's edit cannot leave this one's colours behind and a server
that always refuses cannot loop it.

**Delta.** The owner's last `resultId` and raw `data` are kept. With both, ask
`full/delta` with `previousResultId`. Its answer is either tokens (`data`) or edits (`edits`);
edits are sorted by start and applied from the back to the kept array. Edits that do not fit
discard the state and the buffer is asked `full`. The state is updated from every answer, before
the staleness check: a late answer is still the server's newest base for the next delta.

**Decoding.** The legend is resolved once per server into a table of optional scope ids and
merge policies, indexed by type, with modifiers folded in (below). Decoding happens in the reply closure on
the server's task, against the rope copied when the question was asked, which is the exact text
the answer describes; the main loop only checks the epoch and bulk-loads marks. The relative
array decodes in order; each token's start and end go through UTF-16 conversion on its line. A
token whose type maps to nothing, or that runs off its line, is skipped.

**Storage.** `MarkNamespace` `Tokens`, payload the scope and its merge policy. An answer replaces
the buffer's tokens with `replace_all_with`. A buffer closing drops its state; a server leaving
drops its state but leaves its tokens drawn until the next server answers, or clears them if no
server is left or the next one fails without asking again.

**Drawing.** `TokenDecoration` implements `DecorationProvider`: enabled when the buffer has
tokens, it emits `scope_highlight` for the valid tokens in the visible range.

**Which server.** The first attached server, in the language's configured order, that has
finished its handshake and offers semantic tokens. Two servers' tokens for the same text do not
combine. Servers report in and leave at different times, so the choice is remade on every status
change: a buffer whose server changed drops the old server's delta state and is asked again, and
the old tokens stay drawn until the new server answers.

## Mapping table

Built in, for every server: the standard LSP types below, and `variable.readonly` left to the
grammar, since servers use it for a constant, a `const` binding and a builtin literal alike.
A server's own types and modifiers are rules in its `[language-server.<name>.semantic-tokens]`
table (`semantic/rules.rs`), keyed by a VSCode-style selector: `type`, `type.modifier...`, or
`*.modifier...`. A value is a scope (merged by replacing), `{ scope, merge }`, or `false` to leave
the tokens to the grammar. Of the rules a token matches, a server's own win over the built-in
ones; then the one naming the most of its modifiers, then one naming its type over `*`, then the
key sorting last. Each legend is read through its server's rules once, into each type's candidate rules in
winning order. The client advertises every type and modifier a rule names.

rust-analyzer's table ships its own types (`builtinType`, `selfKeyword`, `lifetime`, `derive`,
`const`, `static`, `formatSpecifier`, ...), `keyword.controlFlow` as a refining `keyword.control`,
and `*.injected = false` with `keyword.controlFlow.injected = false`. Lean's ships `leanSorryLike`.

| Token type | Scope | Merge |
| --- | --- | --- |
| `namespace` | `namespace` | replace |
| `type`, `class`, `struct`, `interface` | `type` | replace |
| `enum` | `type.enum` | replace |
| `typeParameter` | `type.parameter` | replace |
| `parameter` | `variable.parameter` | replace |
| `variable` | `variable` | refine |
| `property`, `event` | `variable.other.member` | replace |
| `enumMember` | `type.enum.variant` | replace |
| `function` | `function` | refine |
| `method` | `function.method` | replace |
| `macro` | `function.macro` | replace |
| `keyword` | `keyword` | refine |
| `modifier` | `keyword.storage.modifier` | refine |
| `decorator` | `attribute` | replace |
| `label` | `label` | replace |

Unmapped on purpose: `comment`, `string`, `number`, `regexp`, `operator`. A server's token spans
the whole of one, over the grammar's escapes, interpolations and injected text, and knows nothing
more of it than the grammar does.

The standard modifiers other than `readonly` have no built-in rule; `defaultLibrary` in particular
covers all of a standard library, not builtins.

## Not doing, and why

- **`range` requests for the viewport.** A server offering only `range` is asked for the whole
  document. Whole-file answers mean a scroll needs no question, as with inlay hints.
  The cost falls on Lean, which answers `full` only once the whole file has elaborated: after an
  edit near the top of a long file the new colours wait for elaboration to reach the bottom.
  Nothing flashes meanwhile, since the previous answer's marks stay and move with the edits. If
  that wait matters, the evolution is a `range` question for the viewport, for servers that offer
  it without delta, answered ahead of the `full` one.
- **A file broken in its header.** Lean stops elaborating at an error in the `import` block and
  answers only the tokens above it; tokens below fall back to tree-sitter until it is fixed. An
  error anywhere else does not stop elaboration.
- **Placing a late answer through the edits since it was asked.** The marks already carry the
  previous answer through those edits. The known cost: a server that takes longer to answer than
  the typing pause (Lean on a file that elaborates slowly) can have each request cancelled by the
  next during steady typing, so colours update only once typing stops for long enough. If that
  shows up in use, the evolution is to map a late answer through the edits since it was asked.
- **Per-server tables for servers not shipped.** clangd, gopls, typescript-language-server,
  basedpyright and others draw their standard types as they are; their own types
  (`selfParameter`, `member`, `concept`, ...) and `defaultLibrary` mappings belong in their tables
  once they are configured.
- **Multi-line tokens.** The client says it reads none; a server that sends one anyway has it
  dropped rather than clipped per line.
- **A setting to turn it all off.** A server's table can turn off any type with `false`; there is
  no single switch for a server's tokens.

## Testing

- Core: scope interning and `is_within`; theme resolution of a scope id, and after `Theme::set`;
  lowering (overlaps, priority, empties, ordering); the merge (no syntax highlight, refined,
  overriding, replace over a capture beneath it, comparison by capture rather than theme scope,
  unstyled scope).
- keydo_lsp: decoding including a UTF-16 surrogate pair and a token past its line; legend
  resolution with modifiers, merge policies and `injected`; delta application including unsorted and out-of-bounds edits, and the
  state updating from a stale answer; mark gravity (a word character at an end grows the token, a
  space does not, deleting it hides it, adjacent tokens both grow); stale answers dropped; a
  retryable failure re-asks once per version; refresh marks buffers stale; the serving server
  changing hands keeps the old tokens until it answers, and clears them when no server is left; a
  refresh asks again only where that server draws.
- End to end in a terminal, with Lean: tokens arrive after elaboration and colour tactics,
  do-notation and locals; typing at the end of an identifier keeps it one colour; no flash on
  keystrokes; diagnostics still underline. With rust-analyzer: doc comments keep their Markdown,
  `use`/`struct`/`impl` keep their distinct keyword colours, parameters gain theirs.
