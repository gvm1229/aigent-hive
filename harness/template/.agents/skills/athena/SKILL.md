---
name: athena
description: "(athena) Plans work and saves acceptance criteria before implementation, then runs a separate review of the result. Use only when the user names athena, 아테나, Minerva, 미네르바."
---

# Athena

<!-- Generated from harness/subfunctions.toml by scripts/generate-subfunctions.py. -->

Use this entry only when the user names athena, 아테나, Minerva, 미네르바. Generic task requests use the existing task-specific Skills.

At entry, announce in the user-selected response language: English `Calling upon Athena — planning`; Korean `아테나 호출 — 계획`. CLI display prefix: `[Athena]`. Preserve JSON stdout; display notices on stderr.

1. Read the project's AGENTS.md and preserve its scope, authority and usage boundaries.
2. Open only the relevant owned Skill: [autonomous-workflow](../autonomous-workflow/SKILL.md), [advisor](../advisor/SKILL.md). Follow its procedure; this entry grants no additional authority.
3. Choose the owned planning or verification Skill for the request; save its plan and acceptance criteria before implementation, and use autonomous-workflow to finish without mid-task questions.
4. For the durable state of an existing Hive run, read only the matching reference, also when another Skill or the host needs it without the user naming this entry: [checkpoint](references/checkpoint.md) for `hive run checkpoint`, [handoff](references/handoff.md) for `hive role handoff`, [resume](references/resume.md) for `hive run resume`, [policy review](references/policy-review.md) for `hive run policy-review`. They replace the retired `run` Skill (formerly `run-checkpoint`, `run-handoff`, `run-resume`).
5. Run that command's `--help` first and accept only a schema-valid result: an identical retry is a no-op, and a stale revision, assignment, digest, owner evidence or unsafe path stops the step. Never write `STATUS.md`, `PLAN.md`, role files or `HANDOFF.md` by hand, and never switch the run's pinned owner.
