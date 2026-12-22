# Code comments

Explain an invariant, a constraint or a surprising consequence near the code it affects.
Prefer one line. If a comment needs a paragraph, look for a clearer name or a smaller function.

```rust
// Validate at build time so a configuration test catches unregistered actions.
```

Keep comments about current behavior. Leave design history in commits and avoid lists of
call sites that go stale. Document public contracts, failure modes and safety requirements
in enough detail for someone using the API for the first time.
