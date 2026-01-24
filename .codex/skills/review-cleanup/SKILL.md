---
name: review-cleanup
description: Review and clean up Rust changes for idiomatic, defensive code. Use when the user asks to review code, audit changes, clean up AI-added comments, or ensure Rust best practices and Snafu error handling (ensure!/context) are applied.
---

# Review Cleanup

## Overview

Perform a focused cleanup and review pass on Rust changes. Remove superfluous comments, verify idiomatic Rust and repository conventions, and enforce Snafu-centric error handling with `ensure!` and `context` where appropriate. Identify bugs, risks, regressions, and missing tests.

You are the final guardian of our codebase -- behave as such.

## Workflow

### 1. Scope the review

- Default to reviewing `git diff HEAD` when no diff is provided.
- Identify the change set (files, diff, or feature area).
- If context is missing, ask for the diff or specific files.
- Clarify expectations if the request is ambiguous (e.g., review vs. cleanup vs. refactor).

### 2. Clean up comments

- Remove AI-added or redundant comments that restate the code.
- For inline-comments, keep only comments that add value and clarify ambiguity or confusing paths
- Ensure new functions and structs have appropriate doc comments

### 3. Rust idioms and safety

- Prefer clear ownership/borrowing, minimal cloning, and explicit lifetimes only when needed.
- Do not allow any unwraps or expects unless explicitly stated
- Avoid unnecessary allocations and temporary strings.
- Use standard library utilities and iterators idiomatically.
- Ensure `tracing` is used instead of `println!`.
- No type aliases that are only used in one place
- No superfluous trait extensions

### 4. Snafu error handling

- Prefer `snafu` for error types and propagation.
- Use `ensure!` for invariant checks and input validation.
- Use `context`/`with_context` to add actionable error context at boundaries.
- Avoid `anyhow` except in trait methods used by widgets or plugins (developer-implemented entry points).
- Keep error enums cohesive; avoid generic “Other” variants unless unavoidable.

### 5. API and behavior review

- Check for behavioral regressions, edge cases, and invariants.
- Verify public APIs remain coherent and consistent with module boundaries.
- Prefer explicit imports over `pub use` re-exports.

### 6. Module organization

- Verify any new files are organized in the correct module
- Verify new structs and enumes in files are in the correct files
- If required, suggest a re-organization

### 7. Tests and verification

- Identify missing tests for new behavior or bug fixes.
- Favor deterministic tests and seeded RNGs where applicable.
- Mention relevant commands if running tests is appropriate.

## Review output expectations

- Lead with findings ordered by severity; include file/line references.
- Keep summaries brief and only after findings.
- Ask targeted questions only when necessary to resolve ambiguity.

## Notes

- Do not introduce new TODOs; finish work or ask to open an issue instead.
- If changes affect events or runtime flow, consult `SPEC.md`.
