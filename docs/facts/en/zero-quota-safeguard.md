---
schema_version: 1
pair_id: zero-quota-safeguard
topic_slug: zero-quota-safeguard
language: en
counterpart: ../ko/zero-quota-safeguard.md
title: "Legacy Zero Quota Safeguard"
summary: "0.17.0 removed exhaustion stops; earlier choices are read without effect and earlier evidence is kept."
tags: [exhaustion, session, usage, v0-12-0]
aliases: []
sources:
  - "repo:crates/hive-cli/src/usage_control.rs#fn:check_captured_inner#sha256:ddc723efa57e2f294d052ccbb5190aca3e4d5a4e9f541d1f4bf2d966c914a5ed"
  - "repo:crates/hive-cli/src/usage_control.rs#fn:control_session#sha256:9af93dff68b1b41efa104557d5ed2a9340941f1d052f859e3f93f2d55d145b21"
  - "repo:crates/hive-cli/src/user_directives.rs#sha256:43fcdb74657fa5cba7d523b8b3994ce037ce1f0f1e5e0606b0e389b325805fca"
  - "repo:crates/hive-core/src/preferences.rs#sha256:51f6b74be7fb0897e555ddb78bc2e1a0125bba799c510668190ff532772b0859"
  - "repo:crates/hive-core/src/usage_policy.rs#fn:validate_snapshot#sha256:8aa41dc320939f19cfb74491cb323ba1de9803bf790cad2972ef68052631d397"
  - "repo:docs/archive/facts/usage-guard-before-0.13.2.md#sha256:2932a83938b49c193b67e38ba1400c25d3890070dba480674284dc9e2dee07fa"
  - "repo:docs/archive/plans/usage-defaults-0.14.0.md#sha256:3f64e2281b9184166dc381fb32fd27322bbcfc2dfa6aa093fb070a25a9cbc8dd"
  - "repo:docs/guides/installed-usage-guard.md#sha256:89adc9098c04e8d08b88926a8a1b340eca2ae0a869b2dc4c21cbe3dc700c1da7"
  - "repo:docs/research/usage-compatibility-0.13.2.md#sha256:c1a0af5322029735ffdd296e80f561ece89e43e938b94977201be71e29f9cb8b"
  - "repo:harness/skills/usage-monitor/references/control.md#sha256:a0017a29465004c10e8daa7405fd76bd5081bc78d9fefb0055706e92dddbe0ac"
  - "repo:tests/results/public-zero-0.12.0-test.2.json#sha256:f64d29840b056f157c60f0a5f6556c2e5b62990beb8c9c6bfb3285b4aafd7354"
  - "repo:tests/results/usage-compatibility-live-0.13.2.json#sha256:76abaa5e2595b9aeee3797fd612694112e9c8efbbcb43ccfaed49653907aeafc"
links: [installed-usage-guard, quota-reset-session-control]
reviewed_revision: "git:2c804e7809832adcdd9cba8ec1cfd8f4e0bffb6e"
status: active
---

# Legacy Zero Quota Safeguard

0.17.0 removed this safeguard: at 0% requested work goes on and only new automatic work is refused. Earlier choices are read without effect. In 0.13.2 any exhausted window or pool blocked work regardless of credits, and so did missing, stale or invalid usage; opting out needed separate host/session/process consent. 0.13.2 Windows controlled stops passed; billing prevention and natural-reset interruption were never verified. 0.14.0 v2 protection defaulted off. Prior evidence is archived.
