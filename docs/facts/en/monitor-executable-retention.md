---
schema_version: 1
pair_id: monitor-executable-retention
topic_slug: monitor-executable-retention
language: en
counterpart: ../ko/monitor-executable-retention.md
title: "Monitor executable retention"
summary: "Exact monitor cleanup compares full streams after a no-follow quarantine claim."
tags: [monitor, safety, storage]
aliases: [monitor-executable-retention]
sources:
  - "repo:crates/hive-cli/src/run.rs#sha256:eb324c98ed6d62ef7f1fe191ccf16032eeb5dc24da404ecc3c8e320e403ca11d"
  - "repo:crates/hive-cli/src/usage_monitor/upgrade.rs#sha256:751b3d2dba7d64c5429a9c9051bf11d1e414ac30c132394e81c44fc4a0dce656"
  - "repo:docs/research/overhaul/OV142-003.md#sha256:cca4bacca35c316ade0533af924d4c581663be8b62dd20c52eed3198755fe09e"
  - "repo:docs/research/overhaul/OV142-008.md#sha256:3ecf719a27c420dc624a9195c8053b057de12c616a4f334ad7c45a65cd4d07f2"
links: [developer-binary-lifecycle]
reviewed_revision: "git:8edffe0b8ddc102983ba6ad40439d349ea6b7b1c"
status: active
---

# Monitor executable retention

Monitor cleanup keeps the current and previous executables. Exact removal claims a file in a same-parent quarantine, opens it without following links, compares every expected byte in 64 KiB chunks and requires EOF. Read errors, changed bytes and Windows delete-sharing locks preserve the file. The caller retains its 128 MiB snapshot limit. Windows tests cover 51 MiB files, the update cleanup path and the actual prune CLI. A running Windows copy is restored after delete error 5, reported skipped and leaves no claim directory. These tests do not qualify live monitor replacement or other operating systems.

Stable 0.14.2 Windows update verified two retained copies and zero prune candidates.
