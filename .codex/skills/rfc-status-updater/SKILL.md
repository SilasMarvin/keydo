---
name: rfc-status-updater
description: Update RFC metadata and decision log after a final decision and ADR creation. Use to set correct RFC status and append a dated decision entry while preserving append-only decision history.
---

# RFC Status Updater

## Overview

Update RFC status and append a decision entry after decision + ADR creation.

## Inputs

- RFC file path (required)
- ADR file path (required)
- Decision outcome: `ACCEPT | ACCEPT_WITH_CONDITIONS | DEFER | REJECT` (required)
- Decision summary and conditions (required for conditioned acceptance)

## Status Mapping Rules

- `ACCEPT` -> RFC `status: accepted`
- `ACCEPT_WITH_CONDITIONS` -> RFC `status: in_review` until conditions are met/waived
- `DEFER` -> RFC `status: in_review`
- `REJECT` -> RFC `status: rejected`

Notes:
- Do not add an `adr` field to RFC frontmatter; path can be derived by id/slug.
- Keep RFC schema aligned with `docs/rfcs/TEMPLATE.md`.

## Decision Log Rules

- Append a new dated entry under `# Decision Log` (append-only).
- Include:
  - Date
  - Decision outcome
  - ADR path
  - Conditions (if any)
  - Any follow-up gating for implementation

Never rewrite or delete existing decision log history.

## Workflow

1. Read RFC and validate required frontmatter fields.
2. Apply status update per mapping rules.
3. Append decision log entry with ADR reference.
4. Ensure formatting remains valid markdown/frontmatter.
5. Save file.

## Writing Specification

- Keep entries concise and factual.
- Preserve auditable history.
- Do not introduce fields removed from repository templates.

