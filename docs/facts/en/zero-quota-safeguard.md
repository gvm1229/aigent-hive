---
schema_version: 1
pair_id: zero-quota-safeguard
topic_slug: zero-quota-safeguard
language: en
counterpart: ../ko/zero-quota-safeguard.md
title: "Legacy Zero Quota Safeguard"
summary: "Legacy exhaustion protection is preserved by migration; new 0.14.0 v2 policies default off."
tags: [exhaustion, session, usage, v0-12-0]
aliases: []
sources:
  - "repo:crates/hive-cli/src/usage_control.rs#fn:control_session#sha256:d0dfa7afd90b9cd4dbc87bd0c429d21cad12fbf0c6b228b8a1f61dc63a63ad53"
  - "repo:crates/hive-cli/src/usage_control.rs#fn:effective_zero_quota_enabled#sha256:da8f2c23948e9575327b7acc705f1fa8c16d712a49f17f937693603c0c228ac8"
  - "repo:crates/hive-cli/src/usage_control.rs#fn:enforce_captured_inner#sha256:cce314e9541dfd55d28016f19054cb8fe0b32ae376eeda57de940d7501c79968"
  - "repo:crates/hive-cli/src/usage_control.rs#fn:evaluate_host_decision#sha256:feb1a58dd0580ce33c1dbf8c01e93a2e738ea2c7febc1c4989790a5a602e1984"
  - "repo:crates/hive-cli/src/user_directives.rs#sha256:7105037fe778192405a5476d87e26926bf0a4a4464640a42f862c43e5fb84dd6"
  - "repo:crates/hive-core/src/preferences.rs#sha256:19c1b433e0f823668550e5b6c9488b6721053c81d79b1bf1a422d53a818d362c"
  - "repo:crates/hive-core/src/usage_guard.rs#fn:evaluate_all_windows#sha256:d34db66d5e5e9c93493a998f921eb37d75058277fc065d68b3de2cf52b4bd652"
  - "repo:crates/hive-core/src/usage_guard.rs#fn:evaluate_zero_quota#sha256:a2887daf36e5d6364397ae14853ce3028e0eaf8e8fc8490397ffa533b26a5416"
  - "repo:crates/hive-core/src/usage_guard.rs#fn:validate_snapshot#sha256:8aa41dc320939f19cfb74491cb323ba1de9803bf790cad2972ef68052631d397"
  - "repo:docs/archive/facts/usage-guard-before-0.13.2.md#sha256:2932a83938b49c193b67e38ba1400c25d3890070dba480674284dc9e2dee07fa"
  - "repo:docs/archive/plans/usage-defaults-0.14.0.md#sha256:3f64e2281b9184166dc381fb32fd27322bbcfc2dfa6aa093fb070a25a9cbc8dd"
  - "repo:docs/guides/installed-usage-guard.md#sha256:5db4a9dec6972398b8cf218565429528ccce5ca244bbd0c9dc1b6759425ec95d"
  - "repo:docs/research/usage-compatibility-0.13.2.md#sha256:c1a0af5322029735ffdd296e80f561ece89e43e938b94977201be71e29f9cb8b"
  - "repo:harness/skills/usage-guard/references/control.md#sha256:d8762f1d4ea96d7ee0e71eb9eb6922d37d7f28e474f32d8f9a44524966a2a0b1"
  - "repo:tests/results/public-zero-0.12.0-test.2.json#sha256:f64d29840b056f157c60f0a5f6556c2e5b62990beb8c9c6bfb3285b4aafd7354"
  - "repo:tests/results/usage-compatibility-live-0.13.2.json#sha256:76abaa5e2595b9aeee3797fd612694112e9c8efbbcb43ccfaed49653907aeafc"
links: [installed-usage-guard, quota-reset-session-control]
reviewed_revision: "git:2c804e7809832adcdd9cba8ec1cfd8f4e0bffb6e"
status: active
---

# Legacy Zero Quota Safeguard

0.13.2 accepts 0-99% floors. Zero remains enabled: positive quota permits work; any exhausted window/pool blocks regardless of credits or ordinary disable. Missing, stale or invalid usage blocks. Opt-out needs separate exact host/session/process consent. Fresh positive usage permits rechecking; reset acknowledgement cannot clear exhaustion. Zero receipts are turn-bound; new turns stop again. Observed exhaustion forbids checkpoint, knowledge, lint, Git, cleanup and handoff tools. 0.13.2 Windows controlled stops passed; billing prevention and natural-reset interruption remain unverified. Prior evidence is archived. New 0.14.0 v2 protection defaults off; legacy mappings preserve existing choices.
