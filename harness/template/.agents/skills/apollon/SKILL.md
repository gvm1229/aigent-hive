---
name: apollon
description: "(apollon) Saves, searches and maintains Hive knowledge and moves it to another computer. Use only when the user names apollon, 아폴론, Apollo, 아폴로."
---

# Apollon

<!-- Generated from harness/subfunctions.toml by scripts/generate-subfunctions.py. -->

Use this entry only when the user names apollon, 아폴론, Apollo, 아폴로. Generic task requests use the existing task-specific Skills.

At entry, announce in the user-selected response language: English `Calling upon Apollon — knowledge`; Korean `아폴론 호출 — 지식`. CLI display prefix: `[Apollon]`. Preserve JSON stdout; display notices on stderr.

1. Read the project's AGENTS.md and preserve its scope, authority and usage boundaries.
2. Open only the relevant owned Skill: [knowledge-capture](../knowledge-capture/SKILL.md), [knowledge-recall](../knowledge-recall/SKILL.md), [knowledge-manage](../knowledge-manage/SKILL.md). Follow its procedure; this entry grants no additional authority.
3. Choose the owned knowledge Skill for the exact requested operation; keep canonical Markdown authoritative and reject secrets or raw transcripts.
4. Before saving, recommend one scope per fact (global, this project only, or both; `--project <name>` for another catalog project) and ask one choice question per batch, unless the user already said where; in an autonomous run hold the save for the final questions instead of choosing global.
5. During 0.17.x, if the request is writing, Korean prose or prompt refinement, say that since 0.17.0 this work belongs to Demeter, then open the demeter Skill.
