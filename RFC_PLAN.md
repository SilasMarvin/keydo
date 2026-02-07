```md
# RFC / ADR Workflow Spec (AI-First Text Editor Repo)

## Purpose

This repo uses an AI-first workflow for large or structural changes. The goal is to make sweeping edits safer and more intentional by requiring:
- a clearly written proposal (RFC),
- adversarial reviews from specialized agents (correctness + longevity),
- a recorded decision with rationale (ADR),
- and a structured handoff to implementation and verification agents.

This spec defines:
- the repository layout for RFCs and ADRs,
- required YAML frontmatter and file naming rules,
- lifecycle/status rules,
- the agent “skills” to implement (what each does and what it outputs),
- and the orchestration flow that ties them together.

This spec does **not** define exact prompts yet; it defines responsibilities, inputs/outputs, and invariants so prompts can be created later.

---

## Repository Structure

All design artifacts live under `/docs`.

```

/docs
/rfcs
0001-short-slug.md
0002-another-slug.md
/adrs
0001-short-slug-adr.md
0002-another-slug-adr.md

````

### Naming Rules

- RFC filename: `NNNN-slug.md`
- ADR filename: `NNNN-slug-adr.md`
- `NNNN` is a zero-padded integer id (4 digits).
- `slug` is lowercase, words separated by `-`, ASCII only.
- RFC and ADR must share the **same** `NNNN` and `slug`.

Examples:
- RFC: `docs/rfcs/0007-incremental-layout.md`
- ADR: `docs/adrs/0007-incremental-layout-adr.md`

---

## Document Types

### RFC (Request For Comments)

An RFC is a proposal document intended for review **before** implementation.

RFCs are mutable during drafting and review. They may be updated based on review feedback.

### ADR (Architecture Decision Record)

An ADR is a durable record of a decision. It explains the “why” in 5–10 bullets and captures the selected option and consequences.

ADRs should be treated as *append-only* records: if a decision changes later, create a new ADR that **supersedes** the old one.

---

## YAML Frontmatter Requirements

All RFCs and ADRs **must** include YAML frontmatter at the top.

### RFC Frontmatter Schema

Required fields:

```yaml
---
id: 0001
title: "Human readable title"
status: draft  # draft | in_review | accepted | rejected | superseded
date: YYYY-MM-DD
reviewers: []            # list of reviewers/agents or people
issue: "<link or id>"   # may be blank if unknown
owners:
  - "<name or handle>"
adr: null                # path to ADR once decided, otherwise null
supersedes: null         # id or file path
superseded_by: null      # id or file path
---
````

Notes:

* `id` must match the filename prefix `NNNN`.
* `title` should be stable even if slug changes (though slug should not change once published).
* `status` changes across the lifecycle.
* `adr` should be set to the relative path to the ADR once created, e.g. `../adrs/0001-foo-adr.md`.

### ADR Frontmatter Schema

Required fields:

```yaml
---
id: 0001
title: "Human readable title"
status: accepted  # accepted | rejected | deferred | superseded
date: YYYY-MM-DD
rfc: "../rfcs/0001-short-slug.md"
issue: "<link or id>"      # may be blank if unknown
deciders:
  - "<name or handle>"
supersedes: null
superseded_by: null
---
```

Notes:

* ADR `id` and `title` should match the related RFC.
* ADR `rfc` must point to the RFC path.
* ADR `status` expresses the decision outcome.

---

## RFC Required Sections (Content Contract)

Every RFC must include the following sections (headings exact or close enough to be programmatically checked):

1. `# Summary`
2. `# Context / Problem`
3. `# Goals`
4. `# Non-Goals`
5. `# Proposed Design`
6. `# Invariants`
7. `# Alternatives Considered` (must contain at least 2 alternatives)
8. `# Migration / Rollout Plan` (required if the change affects persisted data, file formats, state models, or compatibility)
9. `# Testing Plan`
10. `# Risks & Failure Modes`
11. `# Open Questions` (can be empty, but must exist)
12. `# Decision Log` (append-only list of dated notes)

Minimum quality rules:

* Invariants must be explicit (“must always be true”).
* Alternatives must be non-strawman: each must have at least one realistic pro and con.
* Testing plan must mention what will be tested and what failures it prevents.

---

## ADR Required Sections (Content Contract)

Every ADR must include:

1. `# Decision` (1–2 sentences stating what was decided)
2. `# Why (Rationale)` (5–10 bullet points)
3. `# Alternatives Considered` (at least 2)
4. `# Consequences` (tradeoffs accepted; what gets harder/easier)
5. `# Follow-ups` (links to PRs/issues or “none yet”)

---

## Lifecycle and Status Rules

### RFC Status Progression

* `draft`: initial authoring; requirements gathering and initial proposal writing
* `in_review`: reviewers are actively commenting / blocking / requesting changes
* `accepted`: decision made; implementation may proceed
* `rejected`: decision made not to proceed
* `superseded`: later RFC/ADR replaced this proposal/decision

Rules:

* Implementation should not start until RFC is `accepted` (or `accepted_with_conditions`, see Decision Outcomes).
* On acceptance or rejection, an ADR must be written.
* If a previously accepted decision changes, create a new ADR that supersedes the old ADR and update the RFC/ADR links.

### ADR Status

* `accepted`: approved decision
* `rejected`: decision not to proceed
* `deferred`: decision postponed; missing info or waiting on dependencies
* `superseded`: replaced by a newer ADR

---

## Decision Outcomes

The decision step can result in one of:

* ACCEPT
* ACCEPT_WITH_CONDITIONS
* DEFER
* REJECT

If ACCEPT_WITH_CONDITIONS:

* Conditions must be listed in the ADR (and ideally referenced in the RFC Decision Log).
* Implementation may proceed only once conditions are met (or explicitly waived by the human decider).

---

## The Agent Skills to Implement

Agents are implemented as “skills” that can be invoked independently, but are normally orchestrated by a single workflow runner.

### 1) requirements-interview

**Goal:** Convert an issue statement into structured requirements via Q&A with the human.

**Inputs:**

* Issue description / context (free text)
* Any existing constraints or goals (optional)

**Outputs:**

* Structured requirements summary:

  * Problem statement
  * Goals / non-goals
  * Constraints (perf, compatibility, time, UX)
  * Acceptance criteria draft
  * Known risks
  * Open questions list

**Notes:**

* This skill should ask targeted questions and avoid inventing requirements.

---

### 2) rfc-draft-writer

**Goal:** Create an initial RFC file from interview output.

**Inputs:**

* Structured requirements summary
* Target RFC id + slug (or ability to choose next id)
* Repo conventions (this spec)

**Outputs:**

* New RFC file under `/docs/rfcs/NNNN-slug.md`
* YAML frontmatter with `status: draft`
* All required sections present (may contain TODO markers)

---

### 3) rfc-refinement

**Goal:** Iterate on the RFC until it is “review-ready.”

**Inputs:**

* RFC content
* Any open questions or TODOs
* Human answers to outstanding questions

**Outputs:**

* Updated RFC (same file)
* A “review readiness” checklist result (pass/fail + missing items)

Gate:

* Should fail readiness if required sections are missing or too incomplete.

---

### 4) rfc-correctness-review

**Goal:** Adversarially review the RFC for correctness.

**Inputs:**

* RFC content

**Outputs (structured):**

* Verdict: `APPROVE | REQUEST_CHANGES | BLOCK`
* Top 3 correctness risks
* Missing invariants / edge cases
* Test gaps (what would not be caught)
* Required changes list (actionable)
* Optional: best alternative if current plan is weak

**Notes:**

* This skill should behave like a skeptical reviewer.

---

### 5) rfc-longevity-review

**Goal:** Evaluate the design’s long-term maintainability and alignment with future goals.

**Inputs:**

* RFC content
* A “future goals” reference (optional, if available in repo; otherwise ask human for a short list)

**Outputs (structured):**

* Verdict: `APPROVE | REQUEST_CHANGES | BLOCK`
* Alignment assessment
* Coupling / lock-in concerns + escape hatches
* Extensibility notes (APIs, boundaries)
* Refactor pressure forecast
* Required changes list

---

### 6) review-synthesizer

**Goal:** Merge correctness and longevity reviews into a single actionable change plan.

**Inputs:**

* RFC content
* Correctness review output
* Longevity review output

**Outputs:**

* Consolidated list of requested changes, deduped
* Priority tags: `must / should / could`
* Conflicts between reviewers flagged
* Updated set of open questions

---

### 7) decision-prep

**Goal:** Produce a concise decision brief to help the human decide.

**Inputs:**

* RFC (latest)
* Consolidated review results

**Outputs:**

* Decision options: ACCEPT / ACCEPT_WITH_CONDITIONS / DEFER / REJECT
* A short rationale for each option
* Suggested conditions if ACCEPT_WITH_CONDITIONS
* What is missing if DEFER
* A recommended choice (optional; must be clearly labeled as recommendation)

**Notes:**

* The human is the final decision-maker unless explicitly delegating decision authority.

---

### 8) adr-writer

**Goal:** Create an ADR for the final decision outcome.

**Inputs:**

* RFC file path/content
* Human decision outcome (accept/reject/defer/accept_with_conditions)
* Reasons / conditions from decision-prep and/or the human

**Outputs:**

* New ADR file under `/docs/adrs/NNNN-slug-adr.md`
* YAML frontmatter populated correctly
* 5–10 rationale bullets in `Why (Rationale)`
* Links to RFC and issue
* If decision is superseding an older ADR, fill supersedes/superseded_by

---

### 9) rfc-status-updater

**Goal:** Update RFC metadata to reflect the decision and link the ADR.

**Inputs:**

* RFC file
* ADR file path
* Decision outcome

**Outputs:**

* RFC frontmatter updated:

  * `status: accepted|rejected|superseded`
  * `adr: ../adrs/...`
* RFC Decision Log appended with decision entry and date
* Optional: fill supersedes fields if applicable

---

### 10) implementation-planner

**Goal:** Turn an accepted RFC into a step-by-step execution plan.

**Inputs:**

* Accepted RFC
* Any conditions to satisfy

**Outputs:**

* Milestones / phases (ordered)
* Final acceptance criteria list (clear “done” definition)
* Test plan expansion (unit/integration/perf as needed)
* Rollout plan (flags, migrations, rollback)
* Observability notes (logs/metrics) if relevant

---

### 11) implementation-agent

**Goal:** Implement the change following the plan and RFC.

**Inputs:**

* Accepted RFC
* Implementation plan

**Outputs:**

* Code changes (PR/patch)
* Tests added/updated
* Notes on deviations from RFC (if any)
* Updates to docs if required

---

### 12) verification-agent

**Goal:** Independently verify correctness against acceptance criteria.

**Inputs:**

* Implementation outputs (PR/patch)
* Acceptance criteria + test plan

**Outputs:**

* Checklist results vs acceptance criteria
* Tests executed/added
* Edge cases verified
* Perf/regression assessment where applicable
* Recommendation: ship/no-ship + rationale

---

### 13) closure-agent

**Goal:** Finalize the paper trail and close the loop.

**Inputs:**

* RFC
* ADR
* Implementation PR/patch references
* Verification results

**Outputs:**

* RFC Decision Log updated with implementation links + “done”
* ADR Follow-ups updated with PR links (optional)
* Create follow-up issues for remaining work (optional)
* Ensure statuses are consistent and links resolve

---

## Orchestration Flow (How These Skills Are Used Together)

A single orchestrator should manage the typical workflow:

1. Run `requirements-interview`
2. Run `rfc-draft-writer`
3. Loop:

   * Run `rfc-refinement`
   * If not review-ready, ask human remaining questions and repeat
4. Run `rfc-correctness-review`
5. Run `rfc-longevity-review`
6. Run `review-synthesizer`
7. If reviews request changes, loop back to refinement (human answers questions as needed)
8. Run `decision-prep`
9. Human decides outcome
10. Run `adr-writer`
11. Run `rfc-status-updater`
12. If accepted:

    * Run `implementation-planner`
    * Run `implementation-agent`
    * Run `verification-agent`
    * Run `closure-agent`

---

## Core Invariants of This System

* Every accepted or rejected RFC must have a corresponding ADR.
* RFC and ADR must share the same id/slug.
* RFCs are mutable; ADRs are records and should be superseded rather than rewritten.
* No implementation should begin until an RFC is accepted (or accepted-with-conditions and conditions are met/waived).
* Reviews must output a clear verdict and actionable required changes.

---

## Implementation Notes (for the Agent Implementing This System)

* Build utilities/helpers to:

  * generate the next RFC id,
  * create slugs from titles,
  * validate required sections exist,
  * read/write YAML frontmatter safely,
  * update Decision Logs append-only,
  * ensure links between RFC and ADR resolve.

* Keep skill outputs structured so they can be chained:

  * prefer JSON-like blocks internally even if the final artifact is Markdown.

* Do not hallucinate repo paths or ids: compute or discover them deterministically.

---

```
::contentReference[oaicite:0]{index=0}
```

