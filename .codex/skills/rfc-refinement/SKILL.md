---
name: rfc-refinement
description: Refine an existing RFC until it is review-ready by resolving TODOs, placeholders, and open questions through repo exploration and targeted user clarification. Use when an RFC draft exists and needs to reach in_review quality.
---

# RFC Refinement

## Overview

Improve an existing RFC in `docs/rfcs/` until it is ready for review.

Primary objective:
- Close all TODO-style placeholders and all open questions before review readiness.

This skill should investigate the repository independently first, then ask the user only for decisions that cannot be resolved from available context.

## Inputs

- Target RFC file path (required), for example `docs/rfcs/0003-agentic-workflow.md`
- Optional additional constraints from the user

## Completion Criteria

An RFC is review-ready only when all are true:
- No unresolved placeholders remain (for example `TODO`, `TBD`, `[NEEDS_INPUT: ...]`, `???`).
- `# Open Questions` is either empty or explicitly says `None`.
- Required RFC sections are present and materially complete.
- Alternatives are realistic and include concrete tradeoffs.
- Invariants, testing plan, and risks are specific and verifiable.
- `# Development Principles Alignment` references `docs/development-principles.md`.
- The development-principles mini questionnaire is complete with one short sentence for each principle (1-5).
- The development-principles checkbox is checked by the human author (user), not by the agent:
  - `- [x] I reviewed the development principles and verified this RFC aligns with them.`

## Writing Specification

- Be succinct and precise.
- Preserve all material user constraints and context.
- Do not invent approvals, commitments, or timelines.
- If uncertainty remains, call it out explicitly and ask targeted follow-up questions.
- Avoid redundant restatement across sections.

## Workflow

### 1. Ground on repository context

Before editing, inspect:
- `docs/rfcs/TEMPLATE.md`
- `docs/rfcs/README.md`
- `docs/development-principles.md`
- Relevant ADRs and neighboring RFCs
- Specs and architecture docs (`SPEC.md`, `ARCHITECTURE.md`) when relevant
- Nearby code paths affected by the RFC

### 2. Audit gaps in the target RFC

Identify and list:
- Placeholder markers (`TODO`, `TBD`, `[NEEDS_INPUT: ...]`, `???`)
- Incomplete or weak sections
- Contradictions or ambiguities
- Open questions that may be answered from repository context

### 3. Resolve independently first

- Fill gaps using evidence from docs/code/context.
- Tighten acceptance/testing language to be verifiable.
- Strengthen alternatives and tradeoffs to avoid strawman options.

### 4. Ask only necessary clarification questions

Ask the user only when unresolved items are true decision points or missing product intent.

Question style:
- Minimal count, high signal.
- Prefer grouped questions.
- Present concrete options when possible.
- If content is review-ready but the author-attestation checkbox is not checked, ask the user
  to review and check it before setting `status: in_review`.
- The agent must never check or toggle the author-attestation checkbox unless the user explicitly
  instructs it to do so in that turn.

### 5. Apply final edits

- Update the RFC file directly.
- Remove all resolved placeholders.
- Ensure `# Open Questions` has no unresolved items (or is `None`).
- Ensure the development-principles mini questionnaire includes one short sentence for each
  principle and is aligned with `docs/development-principles.md`.
- Set RFC frontmatter `status` to `in_review` only after the user confirms they reviewed the
  principles and wants the attestation treated as complete.

### 6. Report result

Return:
- RFC path updated
- What was resolved autonomously
- Any clarifications requested
- Whether RFC is now review-ready

## Quality Bar

- No placeholder leakage.
- No unresolved open questions.
- No loss of important context.
- Clear invariants and falsifiable claims.
- Development-principles mini questionnaire is complete and coherent with
  `docs/development-principles.md`.
- Reviewers can evaluate the design without asking basic scoping questions.
