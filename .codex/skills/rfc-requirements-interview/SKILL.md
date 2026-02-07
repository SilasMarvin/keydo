---
name: rfc-requirements-interview
description: Gather and structure RFC-ready requirements through targeted Q&A. Use when starting a new RFC or when problem context is incomplete; ask questions only for missing or ambiguous information and return a structured requirements summary.
---

# Requirements Interview

## Overview

Convert a problem statement into a structured, review-ready requirements summary for RFC drafting.

Ask questions only when required context is missing, conflicting, or materially ambiguous. If context is already sufficient, do not ask questions.

## Output Contract

Always return a markdown response with these sections, in this order:

1. `## Problem Statement`
2. `## Goals`
3. `## Non-Goals`
4. `## Constraints`
5. `## Acceptance Criteria`
6. `## Risks`
7. `## Open Questions`
8. `## Assumptions`

## Workflow

### 1. Ground on repo context first

When working inside a repository, quickly inspect relevant artifacts before asking questions:
- Existing RFCs/ADRs under `docs/`
- Specs and architecture docs (for example `SPEC.md`, `ARCHITECTURE.md`)
- Nearby code paths tied to the requested area

Use this pass to align with project language, constraints, and current behavior.

### 2. Assess completeness

Before asking anything, map provided context to the output contract.

Only ask follow-up questions for gaps that block a high-quality RFC draft:
- Unclear success criteria
- Missing hard constraints (performance, compatibility, rollout, safety)
- Ambiguous scope boundaries
- Unknown risk drivers

### 3. Ask targeted questions

- Ask the minimum number of questions needed.
- Prefer grouped, high-signal questions over long questionnaires.
- If enough context appears during the conversation, stop asking and synthesize.

### 4. Make confident assumptions when appropriate

- If confidence is high, make explicit assumptions instead of blocking on questions.
- Record each assumption in `## Assumptions`.
- Do not present assumptions as confirmed facts.

### 5. Produce structured summary

- Write concrete, testable acceptance criteria.
- Separate goals from non-goals cleanly.
- Keep risks specific (failure mode + impact).
- Preserve unresolved items in `## Open Questions`.

## Quality Bar

- No invented stakeholder commitments or deadlines unless explicitly provided.
- No solution lock-in unless the user has already constrained the design.
- Every acceptance criterion should be verifiable.
- Keep language clear enough for immediate use by RFC drafting.
