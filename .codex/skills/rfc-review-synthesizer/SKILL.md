---
name: rfc-review-synthesizer
description: Run end-to-end RFC review by orchestrating correctness and longevity specialist reviews and synthesizing changes. Use as the default review entrypoint for RFCs.
---

# RFC Review Synthesizer

## Overview

Default orchestrator for RFC review. This skill coordinates:
- `rfc-correctness-review`
- `rfc-longevity-review`
- Internal synthesis of both review outputs (no separate synthesizer skill)

## Inputs

- Target RFC path (required)

## Workflow

1. Run `rfc-correctness-review` on the RFC.
2. Run `rfc-longevity-review` on the RFC.
3. Synthesize both outputs into one deduplicated change plan with `must/should/could` priority tags.
4. If synthesis requests changes, return prioritized change list and route back to `rfc-refinement`.

## Output Contract

Always return:

1. `## Correctness Verdict`
2. `## Longevity Verdict`
3. `## Consolidated Changes (must/should/could)`
4. `## Reviewer Conflicts`
5. `## Updated Open Questions`
6. `## Next Action`

## Writing Specification

- Keep outputs concise and actionable.
- Do not hide specialist disagreements.
- Preserve technical nuance while avoiding duplicated prose.
