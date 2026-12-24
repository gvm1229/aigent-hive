# Knowledge And Preservation

## Canonical locations

| Content | Location |
| --- | --- |
| Status, plan index, handoff, postponed work | `docs/state/` (04) |
| Active checklists | `docs/plans/active/` |
| Completed or superseded history | `docs/archive/` |
| Decisions, research, architecture, guides | matching `docs/` directory |
| Atomic source facts | `docs/facts/en/`, `docs/facts/ko/` |

## User and source fact gates

- Consumer fact classification, `hive knowledge remember`, forgetting, and secret/ephemeral capture
  prohibitions follow `harness/skills/knowledge-capture/SKILL.md` (Wiki disabled means no mutation;
  never capture secrets, raw transcript, complete conversation, hook payload, tool output, or runtime state).
- Before the final response, a material source task records an agent-reviewed task fact: the
  smallest current-truth English/Korean pair with outcome, artifact or tool, criteria, and a bounded
  originating request summary. Do not duplicate a user fact without distinct user-global value.
- External artifacts stay outside the source corpus: record only a safe locator and reviewed
  Hive fact. Editless or non-durable tasks need none.

## Current-truth preservation

- Update the canonical topic; append no correction diary.
- Before shortening or removing knowledge, move every valid durable claim to the smallest current
  canonical locator, reachable from the docs index.
- Remove active knowledge only when deprecated, incorrect, or superseded; record reason and
  replacement. Recover from Git history; erasing it needs exceptional authority.
- A PR that removes a feature deletes its code and documents together; only the decision record
  keeps the reason.
- A suppression record contains only a locator or fingerprint, reason, and replacement.
