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
  - "repo:crates/hive-cli/src/main.rs#fn:check_usage#sha256:c0b665f096c3d131dfc812763f021a9473f42ff0fb39ceba7e2c66d2d4a9b34d"
  - "repo:crates/hive-cli/src/main.rs#fn:probe_native_usage#sha256:a8fe3b59a9ac5edb87522cae55ee9b905f5c38f09e19a41c7f33c29aaba3e0e6"
  - "repo:crates/hive-cli/src/usage.rs#fn:allows_native_fallback#sha256:862acff90b52caa357ca9c329303a950ad6ae69796baba36cfc281b13d62898c"
  - "repo:crates/hive-cli/src/usage.rs#fn:native_then_fallback#sha256:76e6bc071541f98bb5d1101f5ea2b1253e14d80feb619d4a6bf02cf786f0f57c"
  - "repo:crates/hive-cli/src/usage.rs#fn:normalize_output_for_account#sha256:5a8df95f8bbdc81680603fd4ad4c8d7b36a33bfffa9794728828ee55c99c5cff"
  - "repo:crates/hive-cli/src/usage.rs#fn:read_codex_native_with_account_recovery#sha256:5c8e489e195e6feebdc0a6ccafb237fc7bef91b650f759d5297e732ac5518759"
  - "repo:crates/hive-cli/src/usage_control.rs#fn:native_then_consented_fallback#sha256:ccb056e3bcd7a85011dfe162d79fea9ac1948b5d7272f99ea7eedb2c78f0b15a"
  - "repo:crates/hive-cli/src/usage_control.rs#fn:read_usage_snapshot#sha256:7d64bd6663a547b2d2a6d3dd7b2f2f70a1cc7c8f82a7efeac593091733619fc3"
  - "repo:crates/hive-cli/src/usage_control/manual.rs#sha256:362ec82ab319e69b611cf21c273eff726effa3896fccef573978135c46c5fe0a"
  - "repo:crates/hive-cli/src/usage_monitor/sensor.rs#sha256:76278a8591cb02240d6811f9796908f28b1ebff59d8401000db493099305c598"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:describe_result#sha256:de0899e40d65d5e17948a507afce719418a58b9fdce97f8d6001f1dc8ce535b1"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:project_preferences#sha256:5753d2b714ab9936afcfa7844c856307bbf5f60c152dacceed450856fb411c1e"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:validate_config_semantics#sha256:5f05a33016f6939414b27dc70494fd288911fed82f8e311550cd71225381bad3"
  - "repo:crates/hive-core/src/preferences.rs#sha256:2d1fea50fb62354572463b22618bbb6b568fe94b0eadb5d5e8d411b68a7d3894"
  - "repo:docs/decisions/ADR-0010-native-first-usage-sensors.md#sha256:4e753ff25c9c2c604b59b60d27cace205a8e5f7cf377538db6dd6156835f0408"
  - "repo:docs/decisions/ADR-0032-usage-monitor-only.md#sha256:22c6c2e8c26b6bc0def2d0ecb8d0920e9846aa0cdcc00d6224fc84df7652f215"
  - "repo:harness/skills/user-setup/SKILL.md#sha256:4ab2027757f52985fc76e55bb49378f6fe1160872a87c76398a4db737f3276f9"
  - "repo:tests/results/usage-current-app-0.13.1.json#sha256:107a03e8a27f3c3a64de9c34a9b74de7d83f8ced835b318a547d04914c9476c9"
  - "repo:tests/results/usage-sensor-soak-0.13.1.json#sha256:0765e3e50a78ec7b1d58be1fc030a0641ea82413ec1c43b46ddb335fe7079df7"
links: [automatic-dispatch-guard, supported-hosts]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# Usage Sensor Policy

Qualified native reads come first. CodexBar needs consent and allowlisted unavailable/unsupported results, never limited usage. A missing requested account permits one digest-free retry only for one complete authenticated account. Missing, duplicate, malformed, stale or limited data can only hold back new automatic work. Before 0.14.0, quick setup used 20% and setup probed before offering fallback. New v2 settings default off; manual usage show only observes. The 0.13.1 monitor uses a fresh native backup, 5s per path, same provider. Windows frozen-reader proof: 1,810s, 115/115 valid, eight connections, one fallback, zero false 60s gaps; reasoning, AI-child, tool and direct-resume checks passed.
