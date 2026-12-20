---
schema_version: 1
pair_id: quota-reset-session-control
topic_slug: quota-reset-session-control
language: en
counterpart: ../ko/quota-reset-session-control.md
title: "Session-Bound Reset-Only Control"
summary: "0.13.1 reset comparison excludes expired observations and prior-process baselines; floor and zero-quota protection remain."
tags: [reset, session, usage]
aliases: []
sources:
  - "repo:crates/hive-cli/src/usage_control.rs#fn:enforce_captured_inner#sha256:cce314e9541dfd55d28016f19054cb8fe0b32ae376eeda57de940d7501c79968"
  - "repo:crates/hive-cli/src/usage_control.rs#fn:observe_usage#sha256:ca14a23d51763fbb645c295f4edcb0511baf5f375b2bfdbe9a5deb8ac019861d"
  - "repo:crates/hive-cli/src/usage_monitor.rs#fn:claim_halt#sha256:3d1fd8bdc7c0be2319c654f84a8165d524859a1a70b13446d962903d3f0e748d"
  - "repo:crates/hive-cli/src/usage_monitor.rs#fn:controller_loop#sha256:1de5c8d03e02b4c7d1e8cd3682d17f3b9b2510345945005d4715616726877f70"
  - "repo:crates/hive-cli/src/usage_monitor.rs#fn:dispatch_halt#sha256:dabdf531bf0a6f6737342f141268a2f09f5be78b352604540cbc2f788c7c30a6"
  - "repo:crates/hive-cli/src/usage_monitor.rs#fn:reset_already_dispatched#sha256:d298f3030f336694511b69b407cff6a8e85e17cde7c0c123ee6e55366f4bc16b"
  - "repo:crates/hive-cli/src/usage_monitor/state.rs#fn:observation_gap_monotonic#sha256:9c654546e8092c568a6d3c5029a7eb53edac2e9425f516963fb4ecdd3b762531"
  - "repo:crates/hive-cli/src/usage_monitor/state.rs#fn:observe_confirmed#sha256:1b9b7db89892eb76132dbe870678e9d1cb9abba4e0cfc665dbb6d7e53788e136"
  - "repo:crates/hive-cli/src/usage_monitor/state.rs#fn:record_query_after_start#sha256:565d6457a66bdd21eb6718113aef117711928616b7348b0de63804cec6bf0fb8"
  - "repo:crates/hive-cli/src/usage_monitor/state.rs#fn:reset_already_dispatched#sha256:ff6de177c17f7b7868daede3f517735fb8ad8631dd54a1dd56eedc893fc481b0"
  - "repo:crates/hive-core/src/usage_guard.rs#fn:detect_usage_reset#sha256:8a0c5ee9bfbcda062387b8880dfb7aaf5495db6084ed4ab96e766d863c0d27f5"
  - "repo:crates/hive-core/src/usage_guard.rs#fn:official_recovery_signal#sha256:9be3db1cbda479edb89c17cbafb26b2b0d92c2e8a046fe3ff478ec05516b7364"
  - "repo:docs/decisions/reset-stop-boundary.md#sha256:f8b3f933a7275d5375d60aa08b30e1434e2a9c5037125708d5627269b78b210a"
  - "repo:docs/guides/installed-usage-guard.md#sha256:7becd1d629d8142f34ce0472a42b25a3f2386e4116c3b91610fc2b609b5ee4fa"
  - "repo:docs/research/public-test-0.13.0.md#sha256:c831b239c282a19ee42a0cbf9779484f044bd973425d61f319e9c9947de7a2f9"
  - "repo:docs/research/release-0.13.0.md#sha256:6b143f2aa5a5a0f4f6a484412470eef818af07151a983edfab5c3988e5cf7840"
  - "repo:docs/research/session-stop-0.12.1.md#sha256:a83c10e682047b37e2bf81c9eaa5a333f152fea87033b865ffb5a3cfd834ad31"
  - "repo:docs/research/stable-release-0.13.0.md#sha256:75d8a1e6acf84fcb526d57d93166edfcfb52964591cf207fa733fe6ff3fa1b4b"
  - "repo:docs/research/usage-preflight-baseline-0.13.1.md#sha256:28e926a63e9f99f22b8c1331956d0bdb12959af37d29c867cb7234e1ed534761"
  - "repo:docs/research/usage-stop-notice-0.12.1.md#sha256:58148052d858dec443c5d8231c0ad91c7748dfd8e54e2a5b5939e6fc5790cffd"
  - "repo:tests/results/session-stop-one-shot-code-0.12.1.json#sha256:f97ceca1df94fff473e56240f8db49dce4ffe644b455154439008e67a3c21b56"
  - "repo:tests/results/session-stop-one-shot-installation-0.12.1.json#sha256:bbc233760b14fc02ebf35467618df2e59c26bab4e549806634a3c96d058d2371"
  - "repo:tests/results/session-stop-one-shot-qualification-0.12.1.json#sha256:000da296ad912dc0d30d30baed0f79f8a88193d6b09606bd75eff29e1dbe4406"
  - "repo:tests/results/session-stop-partial-windows-0.12.1.json#sha256:1f1d27dae9ef95f345c39fa018dce9f01b752cd765d24de3609b1ac7280a4071"
  - "repo:tests/results/usage-preflight-baseline-0.13.1.json#sha256:863442407f17d14fe0f89fd5c296ca8b7214361b3916b10820320df12b164c7e"
links: [automatic-dispatch-guard, installed-usage-guard, usage-stop-notice]
reviewed_revision: "git:2c804e7809832adcdd9cba8ec1cfd8f4e0bffb6e"
status: active
---

# Session-Bound Reset-Only Control

The opt-in 0.13.0 monitor stops local Windows tasks once on an observed reset or a 60s valid-reading gap. Poll starts are 15s apart, with 5s timeouts and 2s retries. No resume lock or acknowledgement exists; direct resume and new input remain possible. History prevents replay after restart; preflight deduplicates monitor-handled resets. Threshold and zero checks remain. The qualified 0.12.1-dev prototype proves four real native stops in 283–306ms with the app open, 4/4 reads, one-shot regressions and local always-on sensing. The same control/notice code and public test.1 pass three-OS package checks. Other OS, remote/cloud interruption and provider-refill/server-billing cutoff remain unproven.
