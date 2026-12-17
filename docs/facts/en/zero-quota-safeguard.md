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
  - "repo:crates/hive-cli/src/usage_control.rs#sha256:0875086eacd25c05309789063734f40b38c6e134ae74b52631f7a529a4865526"
  - "repo:crates/hive-cli/src/user_directives.rs#sha256:c0a0d65b64f3c4f1b5a68f1cadbfb1ce28ac92eaf6e8271e7ede4f3471f9ffea"
  - "repo:crates/hive-core/src/preferences.rs#sha256:38e76fc0710c4364a59a1cdd9eda55393aeb1391538c5c3c3dafe30609890fe5"
  - "repo:crates/hive-core/src/usage_guard.rs#sha256:83563cd06aafd3e300e2a7546bd962e7da77f7516a1219d137b6ef5ff5e4e101"
  - "repo:docs/archive/facts/usage-guard-before-0.13.2.md#sha256:2932a83938b49c193b67e38ba1400c25d3890070dba480674284dc9e2dee07fa"
  - "repo:docs/archive/plans/usage-defaults-0.14.0.md#sha256:3f64e2281b9184166dc381fb32fd27322bbcfc2dfa6aa093fb070a25a9cbc8dd"
  - "repo:docs/guides/installed-usage-guard.md#sha256:b073869b3e48e2ade5c8c3e51fd3e92b241ff69e1c3d129ee1f78222bdf40da5"
  - "repo:docs/research/usage-compatibility-0.13.2.md#sha256:c1a0af5322029735ffdd296e80f561ece89e43e938b94977201be71e29f9cb8b"
  - "repo:harness/skills/usage-guard/references/control.md#sha256:48887854361dbe6f34014b497493c8922f21fa7202faf6599af1df615cd6739d"
  - "repo:tests/results/public-zero-0.12.0-test.2.json#sha256:f64d29840b056f157c60f0a5f6556c2e5b62990beb8c9c6bfb3285b4aafd7354"
  - "repo:tests/results/usage-compatibility-live-0.13.2.json#sha256:76abaa5e2595b9aeee3797fd612694112e9c8efbbcb43ccfaed49653907aeafc"
links: [installed-usage-guard, quota-reset-session-control]
reviewed_revision: "git:2c804e7809832adcdd9cba8ec1cfd8f4e0bffb6e"
status: active
---

# Legacy Zero Quota Safeguard

0.13.2 accepts 0-99% floors. Zero remains enabled: positive quota permits work; any exhausted window/pool blocks regardless of credits or ordinary disable. Missing, stale or invalid usage blocks. Opt-out needs separate exact host/session/process consent. Fresh positive usage permits rechecking; reset acknowledgement cannot clear exhaustion. Zero receipts are turn-bound; new turns stop again. Observed exhaustion forbids checkpoint, knowledge, lint, Git, cleanup and handoff tools. 0.13.2 Windows controlled stops passed; billing prevention and natural-reset interruption remain unverified. Prior evidence is archived. New 0.14.0 v2 protection defaults off; legacy mappings preserve existing choices.
