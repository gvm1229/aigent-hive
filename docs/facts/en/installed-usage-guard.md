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
  - "repo:crates/hive-cli/src/usage_control.rs#fn:effective_thresholds#sha256:672de75c82e24078a00581c000cefdecd6873b0648f0d68cfaf1654d36347c6e"
  - "repo:crates/hive-cli/src/usage_control.rs#fn:inactive_target_result#sha256:0153796ea237b6fcc8d4df51f14959ed1b42f2f4f6e44a364af5c0355f8b0477"
  - "repo:crates/hive-cli/src/usage_control.rs#fn:open_global_runtime#sha256:375b01e1c5b4dbc24e19d935a4a79679418e0dccdd276a55565fa49080b7c975"
  - "repo:crates/hive-cli/src/usage_control.rs#fn:read_effective_config#sha256:6e9e83eb897a7d97a7b8c2fdfe355df8fb9060baf5596fe5be18546398dd6980"
  - "repo:docs/guides/installed-usage-guard.md#sha256:89adc9098c04e8d08b88926a8a1b340eca2ae0a869b2dc4c21cbe3dc700c1da7"
links: [automatic-dispatch-guard, source-development, usage-guard-thresholds]
reviewed_revision: "git:2c804e7809832adcdd9cba8ec1cfd8f4e0bffb6e"
status: active
---

# Installed Guard Target Boundary

Configured projects use max(global, project); source uses global policy and user-root runtime, never source consumer state. Non-Hive folders receive no per-target controls or state, while setup-free Skills remain available. Session controls require an exact configured target; unrelated damaged graph CURRENT is not authority. Source tasks run one start preflight, not a source-local watcher or repeated tool gate. Since 0.17.0 the opt-in monitor only sends notices and never stops a session. Saved opt-in alone does not establish live monitoring; global monitor disable is allowed outside projects.
