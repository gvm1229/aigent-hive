---
schema_version: 1
pair_id: usage-guard-stop-layers
topic_slug: usage-guard-stop-layers
language: en
counterpart: ../ko/usage-guard-stop-layers.md
title: "Usage Guard Stop Layers"
summary: "The 0.13.2 source validates protocol compatibility and qualifies reset and floor stops on current Windows Codex."
tags: [guard, history, usage]
aliases: []
sources:
  - "repo:crates/hive-cli/src/usage_monitor.rs#fn:controller_loop#sha256:1de5c8d03e02b4c7d1e8cd3682d17f3b9b2510345945005d4715616726877f70"
  - "repo:crates/hive-cli/src/usage_monitor.rs#fn:dispatch_halt#sha256:dabdf531bf0a6f6737342f141268a2f09f5be78b352604540cbc2f788c7c30a6"
  - "repo:crates/hive-cli/src/usage_monitor.rs#fn:monitor_status#sha256:5223ebe318ad905df6b41db3a50de3d8f362c4c7d3522a8e52fbf1a5c20bc837"
  - "repo:crates/hive-cli/src/usage_monitor.rs#fn:record_control#sha256:a4f68172c8470839b14123a9251c65f355a24050903872d2634d704a28c564e9"
  - "repo:crates/hive-cli/src/usage_monitor/state.rs#fn:halt#sha256:60babd367e12722c91f2907e0fbf3ab5e196cc18e510eecdf232de55529557c2"
  - "repo:crates/hive-cli/src/usage_monitor/state.rs#fn:observe_confirmed#sha256:1b9b7db89892eb76132dbe870678e9d1cb9abba4e0cfc665dbb6d7e53788e136"
  - "repo:crates/hive-cli/src/usage_monitor/state.rs#fn:record_session_stop#sha256:152762f4ad35ee1cb602d3f68fc7a5ee39d784839010d8e85949e3ee16616edb"
  - "repo:crates/hive-cli/src/usage_monitor/threshold.rs#sha256:d05c881b16ebda4e05d6748019f788c02f4edaa9747de28aeabb91787dc50ec8"
  - "repo:crates/hive-cli/src/user_directives.rs#sha256:7105037fe778192405a5476d87e26926bf0a4a4464640a42f862c43e5fb84dd6"
  - "repo:docs/archive/facts/usage-guard-before-0.13.2.md#sha256:2932a83938b49c193b67e38ba1400c25d3890070dba480674284dc9e2dee07fa"
  - "repo:docs/research/public-test-0.13.2.md#sha256:138f0f7939a701b13860e9aeaa3c32f85e2723387c4a183d40c5473e7d58435e"
  - "repo:docs/research/stable-release-0.13.1.md#sha256:8bb27b7af203a2a4c6a54dc39aa7fd978075e1fb373e6b6d9617e8550acaef4e"
  - "repo:docs/research/usage-compatibility-0.13.2.md#sha256:c1a0af5322029735ffdd296e80f561ece89e43e938b94977201be71e29f9cb8b"
  - "repo:docs/research/usage-guard-0.13.1.md#sha256:dfe5f7286915bdfb77cf392444bf70ae13fe2a1f54915ff915c73d5d1468937e"
  - "repo:docs/research/usage-guard-stop-comparison.md#sha256:6819e9b5a746e525e045d0a9f0a1e38509f9d9ab04e19efc9944e269c35b3203"
  - "repo:harness/skills/usage-guard/references/control.md#sha256:d8762f1d4ea96d7ee0e71eb9eb6922d37d7f28e474f32d8f9a44524966a2a0b1"
  - "repo:tests/results/public-test-0.13.2-test.2.json#sha256:7eb3e11914f44421bbaa13db06d2b3edfc2c791170586eee259355ec75587005"
  - "repo:tests/results/release-0.13.1-stable.md#sha256:a8c2566122cb825217755f8c9901570e63517e114fbe7a484a7ce6af229e1420"
  - "repo:tests/results/usage-compatibility-live-0.13.2.json#sha256:76abaa5e2595b9aeee3797fd612694112e9c8efbbcb43ccfaed49653907aeafc"
links: [automatic-dispatch-guard, installed-usage-guard, quota-reset-session-control]
reviewed_revision: "git:2c804e7809832adcdd9cba8ec1cfd8f4e0bffb6e"
status: active
---

# Usage Guard Stop Layers

0.13.2-test.2 checks app identity and responses, not version lists. Windows 11 x64 Codex26.1016.8120.0 debug-build controlled readings verified real stops:5%664ms, reset1,078ms, zero1,161ms, new zero turn758ms. App survival and floor/reset resume passed. Public control-script bytes match. Connection, observations and stops stay distinct. Public update preserved data and recovered the0.13.1 incomplete monitor with4+4 fresh samples. Approved reset evidence combines real0-to-100 observation, unchanged detection and live stops; old0.13.1 control failed. Simultaneous natural reset, current AI-child stop and billing cutoff remain unverified. External commands may continue. Prior layers and failures remain archived.
