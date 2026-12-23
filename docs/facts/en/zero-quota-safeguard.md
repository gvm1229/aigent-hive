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
  - "repo:crates/hive-cli/src/usage_control.rs#fn:control_session#sha256:b72336c482fb8493e1f0d2a42fe307924543c76f1bcbd17c31e7c1797ab99864"
  - "repo:crates/hive-cli/src/usage_control.rs#fn:enforce_captured_inner#sha256:fdf9a1e086ed1bdd0baebfe5645cf72323af8ae90385bac456024c03ef72efe0"
  - "repo:crates/hive-cli/src/user_directives.rs#sha256:f6c718e119b5589f14bf469db0d6ece92e0a58aa6a3395f2659ecff7ff9f0b7d"
  - "repo:crates/hive-core/src/preferences.rs#sha256:5d6906b407dfb17bab2214734cb0139e9ddd1685080d4fea4790c05cc3a542bf"
  - "repo:crates/hive-core/src/usage_guard.rs#fn:validate_snapshot#sha256:8aa41dc320939f19cfb74491cb323ba1de9803bf790cad2972ef68052631d397"
  - "repo:docs/archive/facts/usage-guard-before-0.13.2.md#sha256:2932a83938b49c193b67e38ba1400c25d3890070dba480674284dc9e2dee07fa"
  - "repo:docs/archive/plans/usage-defaults-0.14.0.md#sha256:3f64e2281b9184166dc381fb32fd27322bbcfc2dfa6aa093fb070a25a9cbc8dd"
  - "repo:docs/guides/installed-usage-guard.md#sha256:0bf257b79b67dac38dc59e61fe7b94d9568b3b4b104c5e22337198abfa5ffbcb"
  - "repo:docs/research/usage-compatibility-0.13.2.md#sha256:c1a0af5322029735ffdd296e80f561ece89e43e938b94977201be71e29f9cb8b"
  - "repo:harness/skills/usage-guard/references/control.md#sha256:6ebc88c5fb6c652b322cf4dc73f65efd72b32c0763ff613b507f257797f2d708"
  - "repo:tests/results/public-zero-0.12.0-test.2.json#sha256:f64d29840b056f157c60f0a5f6556c2e5b62990beb8c9c6bfb3285b4aafd7354"
  - "repo:tests/results/usage-compatibility-live-0.13.2.json#sha256:76abaa5e2595b9aeee3797fd612694112e9c8efbbcb43ccfaed49653907aeafc"
links: [installed-usage-guard, quota-reset-session-control]
reviewed_revision: "git:2c804e7809832adcdd9cba8ec1cfd8f4e0bffb6e"
status: active
---

# Legacy Zero Quota Safeguard

0.17.0 removed this safeguard: at 0% requested work goes on and only new automatic work is refused. Earlier choices are read without effect. In 0.13.2 any exhausted window or pool blocked work regardless of credits, and so did missing, stale or invalid usage; opting out needed separate host/session/process consent. 0.13.2 Windows controlled stops passed; billing prevention and natural-reset interruption were never verified. 0.14.0 v2 protection defaulted off. Prior evidence is archived.
