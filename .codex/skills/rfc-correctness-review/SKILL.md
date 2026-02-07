---
name: rfc-correctness-review
description: Perform a skeptical, adversarial correctness review of an RFC. Use when an RFC is review-ready and needs a verdict, concrete risks, missing invariants, test gaps, and actionable required changes.
---

# RFC Correctness Review

## Overview

Review RFCs as a skeptical correctness reviewer. Prioritize factual validity, behavioral edge cases, and failure containment over writing polish.

## Inputs

- RFC file path or RFC content
- Optional related code paths/spec references

## Output Contract

Always return markdown with these sections in order:

1. `## Verdict` (`APPROVE | REQUEST_CHANGES | BLOCK`)
2. `## Top 3 Correctness Risks`
3. `## Missing Invariants / Edge Cases`
4. `## Test Gaps`
5. `## Required Changes`
6. `## Best Alternative (Optional)`

## Review Method

### 1. Ground on source context

- Read target RFC and relevant repo docs/code.
- Validate that claims match current architecture and constraints.

### 2. Attack the design

Check for:
- Incorrect assumptions about current behavior
- Hidden state/model transitions
- Error-handling blind spots and rollback gaps
- Concurrency/order/race concerns when relevant
- Migration and compatibility failure modes

### 3. Evaluate verifiability

- Ensure invariants are explicit and falsifiable.
- Ensure tests would catch realistic failures, not only happy paths.

### 4. Issue actionable changes

- Required changes must be specific and implementable.
- Prefer minimal, high-impact corrections.

## Verdict Rules

- `APPROVE`: no material correctness risk remains.
- `REQUEST_CHANGES`: issues exist but are tractable without redesign.
- `BLOCK`: fundamental correctness risk or invalid assumptions require redesign.

## Writing Specification

- Be concise and technically direct.
- Avoid generic feedback.
- Tie each finding to concrete failure behavior.

