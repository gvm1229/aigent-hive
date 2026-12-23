---
schema_version: 1
pair_id: quota-reset-session-control
topic_slug: quota-reset-session-control
language: en
counterpart: ../ko/quota-reset-session-control.md
title: "Session-Bound Reset-Only Control"
summary: "0.17.0 resets only send a notice; reset comparison still excludes expired observations and prior-process baselines."
tags: [reset, session, usage]
aliases: []
sources:
  - "repo:crates/hive-cli/src/usage_control.rs#fn:enforce_captured_inner#sha256:fdf9a1e086ed1bdd0baebfe5645cf72323af8ae90385bac456024c03ef72efe0"
  - "repo:crates/hive-cli/src/usage_control.rs#fn:observe_usage#sha256:9925d28125da9d9d93f5cdf0043566bf937999851b08540bc4a5e9bc2f4c2d22"
  - "repo:crates/hive-cli/src/usage_monitor.rs#fn:controller_loop#sha256:0a3f704f9f28d054b55b05efc81766ed8247e686f3f2054b618c2516792b6aa4"
  - "repo:crates/hive-cli/src/usage_monitor/state.rs#fn:observation_gap_monotonic#sha256:9c654546e8092c568a6d3c5029a7eb53edac2e9425f516963fb4ecdd3b762531"
  - "repo:crates/hive-cli/src/usage_monitor/state.rs#fn:observe_confirmed#sha256:0e27c3d8497d5cbdef2fbbe9ad91663a5a8303779cfaa5e3dea446784270d68d"
  - "repo:crates/hive-cli/src/usage_monitor/state.rs#fn:record_query_after_start#sha256:565d6457a66bdd21eb6718113aef117711928616b7348b0de63804cec6bf0fb8"
  - "repo:crates/hive-core/src/usage_guard.rs#fn:detect_usage_reset#sha256:8a0c5ee9bfbcda062387b8880dfb7aaf5495db6084ed4ab96e766d863c0d27f5"
  - "repo:crates/hive-core/src/usage_guard.rs#fn:official_recovery_signal#sha256:9be3db1cbda479edb89c17cbafb26b2b0d92c2e8a046fe3ff478ec05516b7364"
  - "repo:docs/decisions/reset-stop-boundary.md#sha256:3dce4e8783d5cfe01ec514a83ec58ff158a994ca4d0bda548fd6763ae7c3a52f"
  - "repo:docs/guides/installed-usage-guard.md#sha256:2386c898fd9707815d9f844209e7447d9382b680db95369dd7da24d80aed32c3"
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

Since 0.17.0 a reset only sends a notice; every stop below is removed. The opt-in 0.13.0 monitor stopped local Windows tasks once on an observed reset or a 60s reading gap. Poll starts are 15s apart, with 5s timeouts and 2s retries. No resume lock or acknowledgement existed; history prevented replay after restart. The 0.12.1-dev prototype proved four real native stops in 283–306ms with the app open and 4/4 reads. The same code and public test.1 passed three-OS package checks. Other OS, remote/cloud interruption and provider-refill/server-billing cutoff were never proven.
