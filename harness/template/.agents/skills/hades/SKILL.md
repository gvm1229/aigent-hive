---
name: hades
description: "(hades) Cleans up temporary files Hive made on its own, measures Hive storage and previews what can be cleaned up. Use only when the user names hades, 하데스."
---

# Hades

<!-- Generated from harness/subfunctions.toml by scripts/generate-subfunctions.py. -->

Use this entry only when the user names hades, 하데스. Generic task requests use the existing task-specific Skills.

At entry, announce in the user-selected response language: English `Calling upon Hades — cleanup`; Korean `하데스 호출 — 정리`. CLI display prefix: `[Hades]`. Preserve JSON stdout; display notices on stderr.

1. Read the project's AGENTS.md and preserve its scope, authority and usage boundaries.
2. Hive removes the temporary items it created on its own before ordinary commands and reports every removed path as a Hades notice; pass that notice on unchanged.
3. Inspect exact storage, prune or uninstall candidates through existing CLI previews; `hive storage` lists cleanup items still waiting (in use, locked or inside a retention window) and why. Apply removal only with the required exact authority; cleanup planning grants no deletion authority.
4. Register every worktree an agent or subagent creates with `hive storage worktree register --path <worktree>` and every plan-item scratch folder with `hive storage scratch register --path <folder> --plan-item <id>`; Hades removes only registered folders, after their conditions hold, and `hive prune --dry-run` shows what it would remove and why.
