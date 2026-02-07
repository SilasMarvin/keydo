---
name: rfc-orchestrator
description: Orchestrate end-to-end RFC creation and decision workflow using repository RFC skills. Use as the default entrypoint to go from idea to review-ready RFC, decision, ADR creation, and RFC status update.
---

# RFC Orchestrator

## Overview

Run the RFC workflow end-to-end using existing specialized skills.

This is the default skill to create and finalize RFCs correctly.

## Managed Skills

- `rfc-requirements-interview`
- `rfc-draft-writer`
- `rfc-refinement`
- `rfc-correctness-review`
- `rfc-longevity-review`
- `rfc-review-synthesizer`
- `adr-writer`
- `rfc-status-updater`

## Inputs

- Problem statement or change request
- Optional constraints, goals, and scope limits
- Optional existing RFC path (if resuming)

## Workflow

### 1. Requirements capture

- Run `rfc-requirements-interview`.
- If context is complete, proceed without extra questions.
- If gaps remain, ask targeted questions and update requirements summary.

### 2. RFC draft creation

- Run `rfc-draft-writer` to create `docs/rfcs/NNNN-slug.md`.

### 3. Refinement loop

- Run `rfc-refinement` on the draft RFC.
- Continue loop until:
  - no unresolved placeholders
  - no unresolved open questions
  - development-principles mini questionnaire is complete
  - author attestation checkbox is confirmed by the human author (user)
  - RFC is review-ready (`status: in_review`)

### 4. Adversarial review

- Run `rfc-review-synthesizer`.
- If output has `BLOCK` or `must` changes:
  - route back to Step 3 (`rfc-refinement`)
  - repeat until review passes

### 5. ADR creation

- After human decision, run `adr-writer`.
- Ensure ADR path is `docs/adrs/NNNN-slug-adr.md`.

### 6. RFC status update

- Run `rfc-status-updater` with RFC path, ADR path, and decision outcome.
- Ensure decision log is appended (append-only).

## Routing Rules

- No implementation planning/coding begins before accepted decision.
- `ACCEPT_WITH_CONDITIONS` keeps RFC in `in_review` until conditions are met/waived.
- `DEFER` keeps RFC in `in_review`.
- `REJECT` sets RFC to `rejected`.
- `ACCEPT` sets RFC to `accepted`.
- The agent must not self-check author-attestation checkboxes; only the human author can attest.

## Output Contract

At each major stage, report:

1. Current stage
2. Artifacts created/updated (paths)
3. Blocking items (if any)
4. Next action

Final report must include:
- RFC path
- ADR path (if decision made)
- Final RFC status
- Outstanding conditions or follow-ups

## Quality Bar

- RFC/ADR ids and slugs are consistent.
- No dropped constraints from user input.
- Review findings are fully addressed or explicitly deferred by human decision.
- Development-principles attestation and mini questionnaire are completed before review.
- Decision trail is auditable from RFC decision log and ADR.
