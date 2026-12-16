---
schema_version: 1
pair_id: upgrade-usage-v0101
topic_slug: upgrade-usage-v0101
language: ko
counterpart: ../en/upgrade-usage-v0101.md
title: "0.10.1 harness 갱신·사용량 정책 복구"
summary: "Historical project state 선인증 migration과 guard disable 없는 변경 threshold 재검사"
tags: [migration, project-upgrade, usage, v0-10-1]
aliases: ["0.10.1 upgrade repair"]
sources:
  - "repo:crates/hive-cli/src/project_upgrade.rs#sha256:71707c2f7956c5cfb8aa2255d85694091b28547bc2cadbd6f82b196830ead24e"
  - "repo:crates/hive-cli/src/usage_control.rs#sha256:87e9bb262ce0a4856cf9832eae6b250a6cce1d710a3749f5ef31c34cf363a7ee"
  - "repo:crates/hive-cli/src/user_install.rs#sha256:7d0cd42c27a8f0df1173b5ced46a809441f65ffc5abebc8646b5d12cf227871a"
  - "repo:crates/hive-projection/src/lib.rs#sha256:b2388bd77861ce67f52ca8e0cfda01810d0f960099fbcc8c2596aad6399b186a"
  - "repo:crates/hive-render/src/lib.rs#sha256:ad9d6b7ca2ce56855e05b1330ad6aa9643de1be436e24152b374d42ef7afeb9f"
  - "repo:docs/guides/installed-usage-guard.md#sha256:9ce4155cd8ba827616f99348a673d98be1fdb40aa65edae06964048577ae4347"
  - "repo:docs/releases/0.10.3.md#sha256:94a75051e50352ff04de8e649b8382db81ee5b6b2ea95276203bdddeedcc2ea8"
  - "repo:harness/project-bases/registry.yml#sha256:6e9425b04b25538acca9e51671d3218789a5d42a44c89a79d9e97c69f06246d3"
links: [historical-project-base-coverage, installed-usage-guard, skill-retirement-migration, usage-guard-thresholds]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# `0.10.1` harness 갱신·사용량 정책 복구

- Project upgrade: historical full base 인증 → 상태 migration → current projection 생성
- Skill 선택: 선언된 merge만 통합, duplicate·unknown ID·tamper 거부
- `0.9.5`: `iterative-execution|ralph-loop` → `verified-workflow` 1개
- 공통 등록표: project·user exact digest, 생성형 공개 시험판 overlay chain, 동결 `v0.10.0` bytes
- Usage halt: effective policy digest 결합과 변경 threshold same-session 재검사
- 재검사: allow 때 old halt 제거, limited·unknown 때 교체, guard disable 없음
- 옛 동일 프로세스 복구 제한은 `0.10.3` 재측정으로 대체. `0.11.0` 초기화 확인은 별도 절차
