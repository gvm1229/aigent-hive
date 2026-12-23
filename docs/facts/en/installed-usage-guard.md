---
schema_version: 1
pair_id: installed-usage-guard
topic_slug: installed-usage-guard
language: en
counterpart: ../ko/installed-usage-guard.md
title: "Installed Guard Target Boundary"
summary: "Configured targets stay separate from monitor health; the monitor only sends notices."
tags: [guard, source, usage]
aliases: ["Installed usage policy"]
sources:
  - "repo:crates/hive-cli/src/usage_control.rs#fn:effective_thresholds#sha256:f8aadcf254bb757920d81ad5a92ba3a398aaaaea630ed0f17cbb121c38be1e41"
  - "repo:crates/hive-cli/src/usage_control.rs#fn:inactive_target_result#sha256:d662c10fc2e4d492842086de63609bd7c2da5b3cbabae6b1e86d2c0b5ef3600a"
  - "repo:crates/hive-cli/src/usage_control.rs#fn:open_global_runtime#sha256:375b01e1c5b4dbc24e19d935a4a79679418e0dccdd276a55565fa49080b7c975"
  - "repo:crates/hive-cli/src/usage_control.rs#fn:read_effective_config#sha256:152be6327c067ec509912e54f214171c705d144fd014724a2da65fa711eb43b3"
  - "repo:docs/guides/installed-usage-guard.md#sha256:68f6f47acdcd721c848e07dfd07f5f7b7a8796dbc0cbfaaa88a0c127b2bcac28"
links: [automatic-dispatch-guard, source-development, usage-guard-thresholds]
reviewed_revision: "git:2c804e7809832adcdd9cba8ec1cfd8f4e0bffb6e"
status: active
---

# Installed Guard Target Boundary

Configured projects use max(global, project); source uses global policy and user-root runtime, never source consumer state. Non-Hive folders receive no per-target controls or state, while setup-free Skills remain available. Session controls require an exact configured target; unrelated damaged graph CURRENT is not authority. Source tasks run one start preflight, not a source-local watcher or repeated tool gate. Since 0.17.0 the opt-in monitor only sends notices and never stops a session. Saved opt-in alone does not establish live monitoring; global monitor disable is allowed outside projects.
