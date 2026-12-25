---
schema_version: 1
pair_id: usage-sensor-policy
topic_slug: usage-sensor-policy
language: ko
counterpart: ../en/usage-sensor-policy.md
title: "사용량 조회 정책"
summary: "검증된 기본 조회·동의한 보조 조회와 v2 비활성 보호·수동 관측의 구분"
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
  - "repo:crates/hive-cli/src/usage_control.rs#fn:read_usage_snapshot#sha256:d4cb42c204ba4ebc7ec59aadb79b25ffac328efa290ee7044a4f4bed7c2c63b8"
  - "repo:crates/hive-cli/src/usage_control/manual.rs#sha256:362ec82ab319e69b611cf21c273eff726effa3896fccef573978135c46c5fe0a"
  - "repo:crates/hive-cli/src/usage_monitor/sensor.rs#sha256:76278a8591cb02240d6811f9796908f28b1ebff59d8401000db493099305c598"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:describe_result#sha256:de0899e40d65d5e17948a507afce719418a58b9fdce97f8d6001f1dc8ce535b1"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:project_preferences#sha256:5753d2b714ab9936afcfa7844c856307bbf5f60c152dacceed450856fb411c1e"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:validate_config_semantics#sha256:3405b445b872f9d201e6d950b884325fe7b5e5726dd17d852fa70193c2399f67"
  - "repo:crates/hive-core/src/preferences.rs#sha256:2d1fea50fb62354572463b22618bbb6b568fe94b0eadb5d5e8d411b68a7d3894"
  - "repo:docs/decisions/ADR-0010-native-first-usage-sensors.md#sha256:4e753ff25c9c2c604b59b60d27cace205a8e5f7cf377538db6dd6156835f0408"
  - "repo:docs/decisions/ADR-0032-usage-monitor-only.md#sha256:22c6c2e8c26b6bc0def2d0ecb8d0920e9846aa0cdcc00d6224fc84df7652f215"
  - "repo:harness/skills/user-setup/SKILL.md#sha256:aa49660e79cc300ae1fb6095ed80ccf0b46030d8a8f8943f243876ac71617188"
  - "repo:tests/results/usage-current-app-0.13.1.json#sha256:107a03e8a27f3c3a64de9c34a9b74de7d83f8ced835b318a547d04914c9476c9"
  - "repo:tests/results/usage-sensor-soak-0.13.1.json#sha256:0765e3e50a78ec7b1d58be1fc030a0641ea82413ec1c43b46ddb335fe7079df7"
links: [automatic-dispatch-guard, supported-hosts]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# 사용량 조회 정책

- 검증된 기본 조회 우선. CodexBar는 허용된 미지원·연결 불가에 별도 동의, 하한 우회 금지
- 요청 계정 부재 시 완전한 인증 계정 하나에 지문 없이1회 재조회. 누락·복수·손상·만료·하한은 새 자동 작업만 보류
- 0.14.0 이전 빠른 설정20%·기본 조회 실패 후 보조 동의. 새 v2 설정은 기본 비활성, 수동 조회는 관측만 수행
- 0.13.1 보조 조회: 새 기본 프로세스·경로별5초·같은 제공자. Windows 고정 조회1,810초·115/115 정상·연결8개·보조1회·허위60초0건, 추론·AI 하위 작업·도구·직접 재개 통과
