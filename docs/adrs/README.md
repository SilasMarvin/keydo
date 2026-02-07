# ADRs

This directory contains Architecture Decision Records (ADRs) that capture final decisions and rationale.

## Purpose

ADRs are used to:
- Record what was decided and why.
- Preserve explicit tradeoffs and consequences.
- Reference alternatives considered at decision time, without duplicating full RFC analysis.
- Provide continuity when decisions evolve over time.

## RFC vs ADR Responsibilities

- RFCs are the source of truth for detailed option analysis, including full pros/cons.
- ADRs should summarize alternatives briefly and point to the RFC section for full analysis.
- This avoids drift between review-time debate artifacts (RFCs) and durable decision records (ADRs).

## Naming

- Filename format: `NNNN-slug-adr.md`
- `NNNN`: zero-padded 4-digit id
- `slug`: lowercase ASCII words separated by `-`

Example: `0001-agentic-workflow-adr.md`

## Lifecycle

Allowed ADR status values:
- `accepted`
- `rejected`
- `deferred`
- `superseded`

## Frontmatter

Use `TEMPLATE.md` in this directory. ADR frontmatter intentionally excludes:
- `issue`
- `supersedes`
- `superseded_by`
