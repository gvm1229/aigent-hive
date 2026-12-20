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
  - "repo:crates/hive-cli/src/main.rs#sha256:51a40afe8a24f55df19a63a64c8e71521ae639cfeea0ac5df42dc1558187510e"
  - "repo:crates/hive-cli/src/usage.rs#sha256:2786b39e858b9f8fb7d5b18506098a2cbdc7c92bbf07d57546029cd66e97b876"
  - "repo:crates/hive-cli/src/usage_control.rs#sha256:6c05e322c1409b66c8a4c6b73fd2bc8acdf3270bd6b3aec72ddaa16975bcb0dc"
  - "repo:crates/hive-cli/src/usage_control/manual.rs#sha256:624f4d5e927e4ed2c3943d867b5b400addab2916c4406722c28b01ef955952ff"
  - "repo:crates/hive-cli/src/usage_monitor/sensor.rs#sha256:16030efe5ef70df9040e251fb46f05cd204e7819c42c692721cb5a5782f4cdeb"
  - "repo:crates/hive-cli/src/user_setup.rs#sha256:1a13606d1b0ab08479b762022c66a206a0e17d04a817f5b18b6801454e8e7b5e"
  - "repo:crates/hive-core/src/preferences.rs#sha256:19c1b433e0f823668550e5b6c9488b6721053c81d79b1bf1a422d53a818d362c"
  - "repo:docs/decisions/ADR-0010-native-first-usage-sensors.md#sha256:4e753ff25c9c2c604b59b60d27cace205a8e5f7cf377538db6dd6156835f0408"
  - "repo:docs/research/usage-guard-0.13.1.md#sha256:dfe5f7286915bdfb77cf392444bf70ae13fe2a1f54915ff915c73d5d1468937e"
  - "repo:harness/skills/user-setup/SKILL.md#sha256:c5b5782ffcb87d70ff7440cf66807307340743ec210432e708a95d3cd74a8af6"
  - "repo:tests/results/usage-current-app-0.13.1.json#sha256:107a03e8a27f3c3a64de9c34a9b74de7d83f8ced835b318a547d04914c9476c9"
  - "repo:tests/results/usage-sensor-soak-0.13.1.json#sha256:0765e3e50a78ec7b1d58be1fc030a0641ea82413ec1c43b46ddb335fe7079df7"
links: [automatic-dispatch-guard, supported-hosts]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# Usage Sensor Policy

Qualified native reads come first. CodexBar needs consent and allowlisted unavailable/unsupported results, never limited usage. A missing requested account permits one digest-free retry only for one complete authenticated account. Missing, duplicate, malformed, stale or limited data blocks enabled protection. Before 0.14.0, quick setup used 20% and setup probed before offering fallback. New v2 protection defaults off; manual usage show only observes. The 0.13.1 monitor uses a fresh native backup, 5s per path, same provider. Windows frozen-reader proof: 1,810s, 115/115 valid, eight connections, one fallback, zero false 60s gaps; reasoning, AI-child, tool and direct-resume checks passed.
