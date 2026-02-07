# RFCs

This directory contains Request for Comments (RFC) documents for major or structural changes.

## Purpose

RFCs are used to:
- Define the problem and constraints clearly before implementation.
- Evaluate multiple realistic alternatives.
- Record explicit invariants, risks, and a test strategy.
- Provide a durable review artifact that informs a matching ADR.
- Align proposals with `docs/development-principles.md`.

## Naming

- Filename format: `NNNN-slug.md`
- `NNNN`: zero-padded 4-digit id
- `slug`: lowercase ASCII words separated by `-`

Example: `0001-agentic-workflow.md`

## Lifecycle

Allowed RFC status values:
- `draft`
- `in_review`
- `accepted`
- `rejected`
- `superseded`

## Frontmatter

Use `TEMPLATE.md` in this directory.

## Development Principles Alignment

- RFC authors must check the template attestation box only after reviewing
  `docs/development-principles.md`.
- This checkbox is author attestation, not automatic approval.
- `rfc-refinement` validates substantive alignment before review readiness.

Example:

```md
# Development Principles Alignment

- [x] I reviewed the development principles and verified this RFC aligns with them.
- Reference: `docs/development-principles.md`
- Principle 1 (future state): This design replaces mode-specific branching with a unified event pipeline that matches the long-term architecture.
- Principle 2 (clean design over compatibility debt): We remove legacy message variants instead of preserving a compatibility layer for obsolete callers.
- Principle 3 (generic and composable extension points): Widget capabilities are exposed via trait-based interfaces rather than widget-type conditionals.
- Principle 4 (developer experience): Plugin APIs use one request/response shape and explicit error contracts, reducing integration ambiguity.
- Principle 5 (explicit constraints and evolution paths): Invariants and failure behavior are documented, and protocol evolution is limited to additive, versioned fields.
```
