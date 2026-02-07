---
name: adr-writer
description: Create ADR files from final RFC decisions. Use after a human decision to write docs/adrs/NNNN-slug-adr.md with correct frontmatter, rationale, alternatives summary, consequences, and follow-ups.
---

# ADR Writer

## Overview

Create an ADR record from the final decision for an RFC.

## Inputs

- RFC file path/content (required)
- Human decision outcome: `ACCEPT | ACCEPT_WITH_CONDITIONS | DEFER | REJECT` (required)
- Decision rationale/conditions (required)
- Deciders list (required; if missing, ask)

## File Creation Rules

### 1. Derive ADR identity from RFC

- Parse RFC filename `docs/rfcs/NNNN-slug.md`.
- Create ADR path `docs/adrs/NNNN-slug-adr.md`.
- Reuse RFC id and title.

### 2. Map decision outcome to ADR status

- `ACCEPT` -> `accepted`
- `ACCEPT_WITH_CONDITIONS` -> `accepted`
- `DEFER` -> `deferred`
- `REJECT` -> `rejected`

### 3. Write ADR with repository schema

Use frontmatter exactly:

```yaml
---
id: NNNN
title: "RFC title"
status: accepted|rejected|deferred|superseded
date: YYYY-MM-DD
rfc: "../rfcs/NNNN-slug.md"
deciders:
  - "<name or handle>"
---
```

Do not add removed fields (`issue`, `supersedes`, `superseded_by`).

## Content Contract

ADR body must include:

1. `# Decision`
2. `# Why (Rationale)` with 5-10 bullets
3. `# Alternatives Considered` as concise summaries with RFC link
4. `# Consequences`
5. `# Follow-ups`

## Workflow

1. Read RFC + decision context.
2. Build concise decision statement.
3. Write rationale bullets that capture why this choice wins now.
4. Summarize alternatives without duplicating RFC full analysis.
5. Record explicit conditions if `ACCEPT_WITH_CONDITIONS`.
6. Save ADR file.

## Writing Specification

- Be concise and durable.
- Preserve critical rationale and tradeoffs.
- Avoid restating entire RFC sections.

