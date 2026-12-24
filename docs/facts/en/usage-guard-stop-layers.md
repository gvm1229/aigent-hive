---
schema_version: 1
pair_id: usage-guard-stop-layers
topic_slug: usage-guard-stop-layers
language: en
counterpart: ../ko/usage-guard-stop-layers.md
title: "Usage Guard Stop Layers"
summary: "0.17.0 removed session stops; earlier 0.13.2 evidence for reset and floor stops on Windows Codex is kept."
tags: [guard, history, usage]
aliases: []
sources:
  - "repo:crates/hive-cli/src/usage_monitor.rs#fn:controller_loop#sha256:0a3f704f9f28d054b55b05efc81766ed8247e686f3f2054b618c2516792b6aa4"
  - "repo:crates/hive-cli/src/usage_monitor.rs#fn:monitor_status#sha256:84dde6135e3d156d223e53e0be095d055cb50336632c96e621bdae371255e024"
  - "repo:crates/hive-cli/src/usage_monitor/state.rs#fn:observe_confirmed#sha256:0e27c3d8497d5cbdef2fbbe9ad91663a5a8303779cfaa5e3dea446784270d68d"
  - "repo:crates/hive-cli/src/user_directives.rs#sha256:43fcdb74657fa5cba7d523b8b3994ce037ce1f0f1e5e0606b0e389b325805fca"
  - "repo:docs/archive/facts/usage-guard-before-0.13.2.md#sha256:2932a83938b49c193b67e38ba1400c25d3890070dba480674284dc9e2dee07fa"
  - "repo:docs/research/public-test-0.13.2.md#sha256:138f0f7939a701b13860e9aeaa3c32f85e2723387c4a183d40c5473e7d58435e"
  - "repo:docs/research/stable-release-0.13.1.md#sha256:8bb27b7af203a2a4c6a54dc39aa7fd978075e1fb373e6b6d9617e8550acaef4e"
  - "repo:docs/research/usage-compatibility-0.13.2.md#sha256:c1a0af5322029735ffdd296e80f561ece89e43e938b94977201be71e29f9cb8b"
  - "repo:docs/research/usage-guard-0.13.1.md#sha256:c6709d2c456ea3dd2032cad1de35452b425bf155fe2874f9d6477965be59c338"
  - "repo:docs/research/usage-guard-stop-comparison.md#sha256:c6fe2a0cdc187b973d80bab3e91e0ac362496aefe9216ec57e53ada149cc9402"
  - "repo:harness/skills/usage-monitor/references/control.md#sha256:a0017a29465004c10e8daa7405fd76bd5081bc78d9fefb0055706e92dddbe0ac"
  - "repo:tests/results/public-test-0.13.2-test.2.json#sha256:7eb3e11914f44421bbaa13db06d2b3edfc2c791170586eee259355ec75587005"
  - "repo:tests/results/release-0.13.1-stable.md#sha256:a8c2566122cb825217755f8c9901570e63517e114fbe7a484a7ce6af229e1420"
  - "repo:tests/results/usage-compatibility-live-0.13.2.json#sha256:76abaa5e2595b9aeee3797fd612694112e9c8efbbcb43ccfaed49653907aeafc"
links: [automatic-dispatch-guard, installed-usage-guard, quota-reset-session-control]
reviewed_revision: "git:2c804e7809832adcdd9cba8ec1cfd8f4e0bffb6e"
status: active
---

# Usage Guard Stop Layers

0.17.0 removed session stops; this is earlier evidence. 0.13.2-test.2 checked app identity and responses, not version lists. Windows 11 x64 Codex26.1016.8120.0 debug-build controlled readings verified real stops: 5% 664ms, reset 1,078ms, zero 1,161ms, new zero turn 758ms. App survival and floor/reset resume passed. Public update preserved data and recovered the 0.13.1 incomplete monitor with 4+4 fresh samples. Approved reset evidence combines real 0-to-100 observation, unchanged detection and live stops; old 0.13.1 control failed. Simultaneous natural reset, AI-child stop and billing cutoff were never verified. Prior layers and failures remain archived.
