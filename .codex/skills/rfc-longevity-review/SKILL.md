---
name: rfc-longevity-review
description: Evaluate RFCs for long-term maintainability, extensibility, and future alignment. Use when an RFC is review-ready and needs adversarial scrutiny for coupling, lock-in risk, and future refactor pressure.
---

# RFC Longevity Review

## Overview

Review RFCs for long-term design quality: maintainability, evolvability, and alignment with likely future goals.

## Inputs

- RFC file path or RFC content
- Optional future-goals reference from repo docs

If future goals are unavailable, infer cautiously from repository direction and ask the user for a short goals list only when required.

## Output Contract

Always return markdown with these sections in order:

1. `## Verdict` (`APPROVE | REQUEST_CHANGES | BLOCK`)
2. `## Alignment Assessment`
3. `## Coupling / Lock-In Concerns`
4. `## Extensibility Notes`
5. `## Refactor Pressure Forecast`
6. `## Required Changes`

## Review Method

### 1. Ground on context

- Read the RFC plus relevant architecture/spec docs.
- Identify current boundaries, ownership seams, and extension points.

### 2. Stress future change

Evaluate:
- API and module boundary flexibility
- Data model and protocol change tolerance
- Plugin/runtime extension impact
- Escape hatches from chosen approach

### 3. Quantify maintenance cost

- Call out where complexity compounds over time.
- Distinguish short-term convenience from long-term drag.

### 4. Require targeted fixes

- Required changes should reduce lock-in or improve boundaries.
- Prefer small structural safeguards over broad rewrites.

## Verdict Rules

- `APPROVE`: design can evolve without disproportionate cost.
- `REQUEST_CHANGES`: maintainability risks exist but can be corrected.
- `BLOCK`: design introduces severe lock-in or structural debt.

## Writing Specification

- Be succinct and concrete.
- Avoid speculative future scenarios without clear mechanism.
- Focus on actionable architecture-level improvements.

