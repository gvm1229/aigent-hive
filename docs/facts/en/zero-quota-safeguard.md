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
  - "repo:crates/hive-cli/src/usage_control.rs#sha256:e440deda9f49a6c0b2b8b037598908ba69ff9af4f17702f9bff5f89e28f19db4"
  - "repo:crates/hive-cli/src/user_directives.rs#sha256:065aec8c612d17267583b0b612b447545aa0d4c5c0449d316ddf7859392197d5"
  - "repo:crates/hive-core/src/preferences.rs#sha256:aabd15cf9067c3993397072cb9ff97d46d7fe60cb7cc9d23dad5d6dcf32c7d34"
  - "repo:crates/hive-core/src/usage_guard.rs#sha256:d292bfa14d8366b658c2c8ef5abb03900b8a869f66e8de3c14e714783fc34626"
  - "repo:docs/archive/facts/usage-guard-before-0.13.2.md#sha256:2932a83938b49c193b67e38ba1400c25d3890070dba480674284dc9e2dee07fa"
  - "repo:docs/archive/plans/usage-defaults-0.14.0.md#sha256:3f64e2281b9184166dc381fb32fd27322bbcfc2dfa6aa093fb070a25a9cbc8dd"
  - "repo:docs/guides/installed-usage-guard.md#sha256:bb38e8b410929906364ebf15845430c8c46dfbfb081a580b7feac47bdb2f0ad6"
  - "repo:docs/research/usage-compatibility-0.13.2.md#sha256:c1a0af5322029735ffdd296e80f561ece89e43e938b94977201be71e29f9cb8b"
  - "repo:harness/skills/usage-guard/references/control.md#sha256:f417dc32e0e1134e7726a482bd7911c7cfba14d9ee59a2e8cadc1e52816228bf"
  - "repo:tests/results/public-zero-0.12.0-test.2.json#sha256:f64d29840b056f157c60f0a5f6556c2e5b62990beb8c9c6bfb3285b4aafd7354"
  - "repo:tests/results/usage-compatibility-live-0.13.2.json#sha256:76abaa5e2595b9aeee3797fd612694112e9c8efbbcb43ccfaed49653907aeafc"
links: [installed-usage-guard, quota-reset-session-control]
reviewed_revision: "git:2c804e7809832adcdd9cba8ec1cfd8f4e0bffb6e"
status: active
---

# Legacy Zero Quota Safeguard

0.13.2 accepts 0-99% floors. Zero remains enabled: positive quota permits work; any exhausted window/pool blocks regardless of credits or ordinary disable. Missing, stale or invalid usage blocks. Opt-out needs separate exact host/session/process consent. Fresh positive usage permits rechecking; reset acknowledgement cannot clear exhaustion. Zero receipts are turn-bound; new turns stop again. Observed exhaustion forbids checkpoint, knowledge, lint, Git, cleanup and handoff tools. 0.13.2 Windows controlled stops passed; billing prevention and natural-reset interruption remain unverified. Prior evidence is archived. New 0.14.0 v2 protection defaults off; legacy mappings preserve existing choices.
