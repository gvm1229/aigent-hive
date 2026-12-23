---
schema_version: 1
pair_id: installed-usage-guard
topic_slug: installed-usage-guard
language: en
counterpart: ../ko/installed-usage-guard.md
title: "Installed Guard Target Boundary"
summary: "Configured targets and opt-in app-preserving interruption remain separate from monitor health."
tags: [guard, source, usage]
aliases: ["Installed usage policy"]
sources:
  - "repo:crates/hive-cli/src/usage_control.rs#fn:effective_thresholds#sha256:f8aadcf254bb757920d81ad5a92ba3a398aaaaea630ed0f17cbb121c38be1e41"
  - "repo:crates/hive-cli/src/usage_control.rs#fn:inactive_target_result#sha256:d662c10fc2e4d492842086de63609bd7c2da5b3cbabae6b1e86d2c0b5ef3600a"
  - "repo:crates/hive-cli/src/usage_control.rs#fn:open_global_runtime#sha256:375b01e1c5b4dbc24e19d935a4a79679418e0dccdd276a55565fa49080b7c975"
  - "repo:crates/hive-cli/src/usage_control.rs#fn:read_effective_config#sha256:b3d935726500dc27f8d44ba25316eb7c9f13849a0f31ca4e69dafd81951fd920"
  - "repo:docs/guides/installed-usage-guard.md#sha256:60cbc417679d6cdc4a943e4800ecd28b78b3c9818ce6eefb169daa3da15e0207"
links: [automatic-dispatch-guard, source-development, usage-guard-thresholds]
reviewed_revision: "git:2c804e7809832adcdd9cba8ec1cfd8f4e0bffb6e"
status: active
---

# Installed Guard Target Boundary

Configured projects use max(global, project); source uses global policy and user-root runtime, never source consumer state. Non-Hive folders receive no per-target controls or state, while setup-free Skills remain available. Session controls require an exact configured target; unrelated damaged graph CURRENT is not authority. Source tasks run one start preflight, not a source-local watcher or repeated tool gate. The qualified opt-in Windows monitor keeps Codex open and permits direct resume without a lock. Saved opt-in alone does not establish live monitoring; global monitor disable is allowed outside projects.
