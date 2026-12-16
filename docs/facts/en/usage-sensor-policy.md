---
schema_version: 1
pair_id: usage-sensor-policy
topic_slug: usage-sensor-policy
language: en
counterpart: ../ko/usage-sensor-policy.md
title: "Usage Sensor Policy"
summary: "Qualified native reads precede consented fallback; disabled v2 protection and manual observation remain distinct."
tags: [sensor, usage]
aliases: ["Native-first usage"]
sources:
  - "repo:crates/hive-cli/src/main.rs#sha256:dfb7f390f62232595cc5ba7a97838f01b8985f9439b7d9b9f00934f7588a7a83"
  - "repo:crates/hive-cli/src/usage.rs#sha256:a665eea78779ce25aa55d35d5a8afa63e60145fbb0837204a615901b07d2435b"
  - "repo:crates/hive-cli/src/usage_control.rs#sha256:87e9bb262ce0a4856cf9832eae6b250a6cce1d710a3749f5ef31c34cf363a7ee"
  - "repo:crates/hive-cli/src/usage_control/manual.rs#sha256:58106dc954511d64286c25ab841371da7511905b3b3ab312e313c1e496ffa1dc"
  - "repo:crates/hive-cli/src/usage_monitor/sensor.rs#sha256:16030efe5ef70df9040e251fb46f05cd204e7819c42c692721cb5a5782f4cdeb"
  - "repo:crates/hive-cli/src/user_setup.rs#sha256:271669063a252c9b2b763f16fc4ce8342f5b62a79df9cd07ca05fdc7e02be69a"
  - "repo:crates/hive-core/src/preferences.rs#sha256:1c698b6dd329c29f407def324b4344e9e59301f62f8156f8ae2443e2f0bc31e9"
  - "repo:docs/decisions/ADR-0010-native-first-usage-sensors.md#sha256:4e753ff25c9c2c604b59b60d27cace205a8e5f7cf377538db6dd6156835f0408"
  - "repo:docs/research/usage-guard-0.13.1.md#sha256:dfe5f7286915bdfb77cf392444bf70ae13fe2a1f54915ff915c73d5d1468937e"
  - "repo:harness/skills/user-setup/SKILL.md#sha256:103d9b59477008c24eae0583f38c45aec09f902dd4345235822ecf92db5a7166"
  - "repo:tests/results/usage-current-app-0.13.1.json#sha256:107a03e8a27f3c3a64de9c34a9b74de7d83f8ced835b318a547d04914c9476c9"
  - "repo:tests/results/usage-sensor-soak-0.13.1.json#sha256:0765e3e50a78ec7b1d58be1fc030a0641ea82413ec1c43b46ddb335fe7079df7"
links: [automatic-dispatch-guard, supported-hosts]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# Usage Sensor Policy

Qualified native reads come first. CodexBar needs consent and allowlisted unavailable/unsupported results, never limited usage. A missing requested account permits one digest-free retry only for one complete authenticated account. Missing, duplicate, malformed, stale or limited data blocks enabled protection. Before 0.14.0, quick setup used 20% and setup probed before offering fallback. New v2 protection defaults off; manual usage show only observes. The 0.13.1 monitor uses a fresh native backup, 5s per path, same provider. Windows frozen-reader proof: 1,810s, 115/115 valid, eight connections, one fallback, zero false 60s gaps; reasoning, AI-child, tool and direct-resume checks passed.
