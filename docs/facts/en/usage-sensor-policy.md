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
  - "repo:crates/hive-cli/src/main.rs#fn:check_usage#sha256:7a7d48f89ea7d0e28320e3189397c82fd43c1c9e4eaf7196bdd36eae0e4c20c6"
  - "repo:crates/hive-cli/src/main.rs#fn:probe_native_usage#sha256:a8fe3b59a9ac5edb87522cae55ee9b905f5c38f09e19a41c7f33c29aaba3e0e6"
  - "repo:crates/hive-cli/src/usage.rs#fn:allows_native_fallback#sha256:862acff90b52caa357ca9c329303a950ad6ae69796baba36cfc281b13d62898c"
  - "repo:crates/hive-cli/src/usage.rs#fn:native_then_fallback#sha256:76e6bc071541f98bb5d1101f5ea2b1253e14d80feb619d4a6bf02cf786f0f57c"
  - "repo:crates/hive-cli/src/usage.rs#fn:normalize_output_for_account#sha256:5a8df95f8bbdc81680603fd4ad4c8d7b36a33bfffa9794728828ee55c99c5cff"
  - "repo:crates/hive-cli/src/usage.rs#fn:read_codex_native_with_account_recovery#sha256:5c8e489e195e6feebdc0a6ccafb237fc7bef91b650f759d5297e732ac5518759"
  - "repo:crates/hive-cli/src/usage_control.rs#fn:native_then_consented_fallback#sha256:ccb056e3bcd7a85011dfe162d79fea9ac1948b5d7272f99ea7eedb2c78f0b15a"
  - "repo:crates/hive-cli/src/usage_control.rs#fn:read_usage_snapshot#sha256:7d64bd6663a547b2d2a6d3dd7b2f2f70a1cc7c8f82a7efeac593091733619fc3"
  - "repo:crates/hive-cli/src/usage_control/manual.rs#sha256:abfc2eca89e05d8414c799f8b355934c39425da54a38791a495d7f753cd08cd1"
  - "repo:crates/hive-cli/src/usage_monitor/sensor.rs#sha256:76278a8591cb02240d6811f9796908f28b1ebff59d8401000db493099305c598"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:describe_result#sha256:38e0f5104cf9ed34e183d448767f078595875c191ad029bbf5431e0a93bdf902"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:project_preferences#sha256:778940705ecb42ab26055c389940a4ba61d890d0b441b6f44a542a6afec8e5dc"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:validate_config_semantics#sha256:d538601d70737f9e78cb0a4977b945870980826835dfe6d8ece7d1950ddc3b8b"
  - "repo:crates/hive-core/src/preferences.rs#sha256:51f6b74be7fb0897e555ddb78bc2e1a0125bba799c510668190ff532772b0859"
  - "repo:docs/decisions/ADR-0010-native-first-usage-sensors.md#sha256:4e753ff25c9c2c604b59b60d27cace205a8e5f7cf377538db6dd6156835f0408"
  - "repo:docs/research/usage-guard-0.13.1.md#sha256:c6709d2c456ea3dd2032cad1de35452b425bf155fe2874f9d6477965be59c338"
  - "repo:harness/skills/user-setup/SKILL.md#sha256:4ab2027757f52985fc76e55bb49378f6fe1160872a87c76398a4db737f3276f9"
  - "repo:tests/results/usage-current-app-0.13.1.json#sha256:107a03e8a27f3c3a64de9c34a9b74de7d83f8ced835b318a547d04914c9476c9"
  - "repo:tests/results/usage-sensor-soak-0.13.1.json#sha256:0765e3e50a78ec7b1d58be1fc030a0641ea82413ec1c43b46ddb335fe7079df7"
links: [automatic-dispatch-guard, supported-hosts]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# Usage Sensor Policy

Qualified native reads come first. CodexBar needs consent and allowlisted unavailable/unsupported results, never limited usage. A missing requested account permits one digest-free retry only for one complete authenticated account. Since 0.17.0 missing, duplicate, malformed, stale or limited data never stops requested work; it can only hold back new automatic work. Before 0.14.0, quick setup used 20% and setup probed before offering fallback. New v2 protection defaults off; manual usage show only observes. The 0.13.1 monitor uses a fresh native backup, 5s per path, same provider. Windows frozen-reader proof: 1,810s, 115/115 valid, eight connections, one fallback, zero false 60s gaps; reasoning, AI-child, tool and direct-resume checks passed.
