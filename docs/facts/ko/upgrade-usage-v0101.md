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
  - "repo:crates/hive-cli/src/project_upgrade.rs#sha256:edd21f4bbeecd2a4f0efa813c737a74e76642aa1a800973cdc083dcd7d1ba6e1"
  - "repo:crates/hive-cli/src/usage_control.rs#sha256:ecad8e40e1f1d5971e2660bf3b5030b50259b5ca2e19cf35aa4525c859a47953"
  - "repo:crates/hive-cli/src/user_install.rs#sha256:8603755c10ff0fadadde4fa09ec58db0cf99ec1cb25006f27c7ca9be3abdb9db"
  - "repo:crates/hive-projection/src/lib.rs#sha256:e1212932ab857f17e8a07116a4ff98dd83f1e4b18650f2196de2e3c500a376be"
  - "repo:crates/hive-render/src/lib.rs#sha256:bdc99485c0ed38d9002b6574c02d9f40e5e795102500de9b51c47961c9d58461"
  - "repo:docs/guides/installed-usage-guard.md#sha256:14f07bf786a0622c321a1b8a974cd73454529326e62a35c854ef9dc84467452d"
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
