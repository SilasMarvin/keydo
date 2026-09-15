# Code Comments

Code comments are meant to do exactly one thing: make the code easier to understand.

If a comment is not a `TODO` and does not make the code easier to understand it should not exist.

A good comment:
- is directly about the code it is around
- only refers to the present state of the code
- is one line

A bad comment:
- references plans or non-existent invariants
- reiterates what the code does verbatim
- acrues debt by explicitly listing things that change like callsites, etc...
- argues with a design that was not chosen, or explains why the code is where it is
- takes three lines to say what one would

One line is the rule, not a target. A comment that needs a paragraph is usually a fact about
the code that the code should be stating itself. Write:

```rust
// Validated here so a bad binding fails the build.
```

not:

```rust
// Here rather than in `run`: a binding naming an unregistered action is a mistake in how
// the editor was assembled, and a config that defers the check can build in a test, pass,
// and still refuse to start.
```

A litimus test: "If I have never seen this codebase and this comment is the first thing I read, is it easy to skim and does it make sense?"
