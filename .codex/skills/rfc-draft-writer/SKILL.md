---
name: rfc-draft-writer
description: Draft and create new RFC files in docs/rfcs from structured requirements. Use when requirements are ready and a new RFC should be written with the next numeric id, normalized slug, required frontmatter, and full required section scaffold.
---

# RFC Draft Writer

## Overview

Create a new RFC file at `docs/rfcs/NNNN-slug.md` from structured requirements.

This skill writes the file directly to disk. It does not stop at a preview unless the user explicitly asks.

## Inputs

- Structured requirements summary (preferred from `rfc-requirements-interview`)
- Optional RFC title
- Optional slug override

If title is missing, derive one from the problem statement and mark uncertainty with `[NEEDS_INPUT]`.

## File Creation Rules

### 1. Choose next RFC id

- Scan existing `docs/rfcs/*.md` filenames matching `NNNN-slug.md`.
- Select the next id as `max(existing_id) + 1`.
- Use zero-padded 4-digit formatting.
- If no RFC exists, start at `0001`.

### 2. Derive slug

- Default: derive slug from title.
- Normalize to lowercase kebab-case ASCII.
- Remove punctuation and collapse repeated separators.
- If slug becomes empty after normalization, use `untitled-rfc`.
- Respect user-provided slug overrides, but normalize them to the same rules.

### 3. Write RFC file

- Path: `docs/rfcs/NNNN-slug.md`
- Start from the repository RFC template shape.
- Always set frontmatter:
  - `id: NNNN`
  - `title: "..."` (quoted string)
  - `status: draft`
  - `date: YYYY-MM-DD` (current local date)
  - `reviewers: []`

## Content Contract

The RFC body must include these sections in order:

1. `# Summary`
2. `# Context / Problem`
3. `# Goals`
4. `# Non-Goals`
5. `# Proposed Design`
6. `# Invariants`
7. `# Development Principles Alignment`
8. `# Alternatives Considered`
9. `# Migration / Rollout Plan`
10. `# Testing Plan`
11. `# Risks & Failure Modes`
12. `# Open Questions`
13. `# Decision Log`

`# Development Principles Alignment` must include:
- `- [ ] I reviewed the development principles and verified this RFC aligns with them.`
- `- Reference: docs/development-principles.md`
- One short sentence for each principle:
  - `- Principle 1 (future state): ...`
  - `- Principle 2 (clean design over compatibility debt): ...`
  - `- Principle 3 (generic and composable extension points): ...`
  - `- Principle 4 (developer experience): ...`
  - `- Principle 5 (explicit constraints and evolution paths): ...`

## Placeholder Policy

When required content is unknown, write explicit placeholders using `[NEEDS_INPUT: ...]`.

Rules:
- Prefer specific placeholders over vague TODOs.
- Do not invent commitments, deadlines, or approvals.
- Keep placeholders actionable and review-friendly.

## Writing Specification

Write for high signal and technical precision:
- Be succinct: prefer short paragraphs and direct statements.
- Preserve information: do not omit user-provided constraints, goals, risks, or context.
- Maintain correctness: if uncertain, mark uncertainty explicitly instead of asserting facts.
- Avoid fluff and motivational language.
- Avoid redundant restatement across sections; reference earlier statements when needed.
- Use concrete, verifiable language (especially for invariants and testing).

Compression rule:
- It is acceptable to compress wording.
- It is not acceptable to compress away meaning, caveats, or constraints.

## Workflow

### 1. Ground on repository context

Inspect these before drafting:
- `docs/rfcs/TEMPLATE.md`
- `docs/rfcs/README.md`
- Existing RFCs in `docs/rfcs/` for style and level of detail

### 2. Map inputs to sections

- Place requirements directly into relevant RFC sections.
- Keep design proposals consistent with stated goals, non-goals, and constraints.

### 3. Draft alternatives

- Include at least two realistic alternatives.
- For each alternative, include at least one concrete pro and one concrete con.

### 4. Write and save file

- Create `docs/rfcs/NNNN-slug.md` on disk.
- Ensure frontmatter id matches filename id.
- Leave the development-principles alignment checkbox unchecked for author attestation.

### 5. Report result

Return:
- Created file path
- Selected id and slug
- Any `[NEEDS_INPUT: ...]` placeholders that still need user input

## Quality Bar

- RFC is internally consistent across sections.
- Acceptance and testing language is verifiable, not aspirational.
- Invariants are explicit and falsifiable.
- No missing required section headings.
