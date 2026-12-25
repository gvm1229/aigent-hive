---
schema_version: 1
pair_id: usage-monitor-targets
topic_slug: usage-monitor-targets
language: en
counterpart: ../ko/usage-monitor-targets.md
title: "Usage Monitor Target Boundary"
summary: "Configured targets stay separate from monitor health; the monitor only sends notices."
tags: [source, usage]
aliases: ["Installed usage policy"]
sources:
  - "repo:crates/hive-cli/src/usage_control.rs#fn:effective_thresholds#sha256:e2b6a02d657a79fb51cdd3fa2676a4874ecee40b5593f140d12c6b05b79ef8eb"
  - "repo:crates/hive-cli/src/usage_control.rs#fn:inactive_target_result#sha256:0153796ea237b6fcc8d4df51f14959ed1b42f2f4f6e44a364af5c0355f8b0477"
  - "repo:crates/hive-cli/src/usage_control.rs#fn:open_global_runtime#sha256:375b01e1c5b4dbc24e19d935a4a79679418e0dccdd276a55565fa49080b7c975"
  - "repo:crates/hive-cli/src/usage_control.rs#fn:read_effective_config#sha256:51e654121d17e1daa671f4fb74292008269a7e26a7fedfcc39fee348cc7122ee"
  - "repo:docs/guides/usage-monitor.md#sha256:8b8d6787e275e33825bf9fb14edce7127c253c8cfc41dcce2beb9eca35251097"
links: [automatic-dispatch-guard, source-development, usage-thresholds]
reviewed_revision: "git:2c804e7809832adcdd9cba8ec1cfd8f4e0bffb6e"
status: active
---

# Usage Monitor Target Boundary

Configured projects use max(global, project); source uses global policy and user-root runtime, never source consumer state. Non-Hive folders receive no per-target controls or state, while setup-free Skills remain available. Session controls require an exact configured target; unrelated damaged graph CURRENT is not authority. Source tasks run one start preflight, not a source-local watcher or repeated tool gate. The opt-in background measurement only sends notices. Saved opt-in alone does not establish live monitoring; global monitor disable is allowed outside projects.
