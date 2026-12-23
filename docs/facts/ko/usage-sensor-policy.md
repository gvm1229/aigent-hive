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
  - "repo:crates/hive-cli/src/main.rs#fn:check_usage#sha256:a5c796da6ffd7e3d78d3de18b36545dc9932c7e9243638c9e359fc2818e1a093"
  - "repo:crates/hive-cli/src/main.rs#fn:probe_native_usage#sha256:a8fe3b59a9ac5edb87522cae55ee9b905f5c38f09e19a41c7f33c29aaba3e0e6"
  - "repo:crates/hive-cli/src/usage.rs#fn:allows_native_fallback#sha256:862acff90b52caa357ca9c329303a950ad6ae69796baba36cfc281b13d62898c"
  - "repo:crates/hive-cli/src/usage.rs#fn:native_then_fallback#sha256:76e6bc071541f98bb5d1101f5ea2b1253e14d80feb619d4a6bf02cf786f0f57c"
  - "repo:crates/hive-cli/src/usage.rs#fn:normalize_output_for_account#sha256:5a8df95f8bbdc81680603fd4ad4c8d7b36a33bfffa9794728828ee55c99c5cff"
  - "repo:crates/hive-cli/src/usage.rs#fn:read_codex_native_with_account_recovery#sha256:5c8e489e195e6feebdc0a6ccafb237fc7bef91b650f759d5297e732ac5518759"
  - "repo:crates/hive-cli/src/usage_control.rs#fn:native_then_consented_fallback#sha256:ccb056e3bcd7a85011dfe162d79fea9ac1948b5d7272f99ea7eedb2c78f0b15a"
  - "repo:crates/hive-cli/src/usage_control.rs#fn:read_usage_snapshot#sha256:7d64bd6663a547b2d2a6d3dd7b2f2f70a1cc7c8f82a7efeac593091733619fc3"
  - "repo:crates/hive-cli/src/usage_control/manual.rs#sha256:41994f9aa8632b7144cb278a8470e342d0357d545cde94cd66add461957a5aa9"
  - "repo:crates/hive-cli/src/usage_monitor/sensor.rs#sha256:b782602d25350512b14031f659376a0d0872432b9d18eda0c03a223a0d845adf"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:describe_result#sha256:16b919e91985b3402775f27a19b1d7d108d89f8fb030e5245928a1b6a598f5d9"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:project_preferences#sha256:c9b2f66152eda46f4d6ef0a55767344bb063ca215d096363b4c92d9a3ad8f774"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:validate_config_semantics#sha256:b23d02265803098fd937257474a02deac7fa94bc5821b724ca8c7efffc43a09a"
  - "repo:crates/hive-core/src/preferences.rs#sha256:5d6906b407dfb17bab2214734cb0139e9ddd1685080d4fea4790c05cc3a542bf"
  - "repo:docs/decisions/ADR-0010-native-first-usage-sensors.md#sha256:4e753ff25c9c2c604b59b60d27cace205a8e5f7cf377538db6dd6156835f0408"
  - "repo:docs/research/usage-guard-0.13.1.md#sha256:8a33172b706d4144f97f99041d55545c2bc7376aa509b49df6ba77fdc8bd1320"
  - "repo:harness/skills/user-setup/SKILL.md#sha256:4ab2027757f52985fc76e55bb49378f6fe1160872a87c76398a4db737f3276f9"
  - "repo:tests/results/usage-current-app-0.13.1.json#sha256:107a03e8a27f3c3a64de9c34a9b74de7d83f8ced835b318a547d04914c9476c9"
  - "repo:tests/results/usage-sensor-soak-0.13.1.json#sha256:0765e3e50a78ec7b1d58be1fc030a0641ea82413ec1c43b46ddb335fe7079df7"
links: [automatic-dispatch-guard, supported-hosts]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# 사용량 조회 정책

- 검증된 기본 조회 우선. CodexBar는 허용된 미지원·연결 불가에 별도 동의, 하한 우회 금지
- 요청 계정 부재 시 완전한 인증 계정 하나에 지문 없이1회 재조회. 보호 활성 시 누락·복수·손상·만료·하한 차단
- 0.14.0 이전 빠른 설정20%·기본 조회 실패 후 보조 동의. 새 v2 보호 기본 비활성, 수동 조회는 관측만 수행
- 0.13.1 보조 조회: 새 기본 프로세스·경로별5초·같은 제공자. Windows 고정 조회1,810초·115/115 정상·연결8개·보조1회·허위60초0건, 추론·AI 하위 작업·도구·직접 재개 통과
