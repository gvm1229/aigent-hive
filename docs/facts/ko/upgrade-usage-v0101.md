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
  - "repo:crates/hive-cli/src/project_upgrade.rs#fn:authenticate_historical_base#sha256:f862afeb71965129d43dce64e232d528ab8182b0e84992675dbaa9bbdd515fa0"
  - "repo:crates/hive-cli/src/project_upgrade.rs#fn:prepare_candidate#sha256:fd9c9480eab61d00bb2d68123ee4f26f9ecef79c0a5d0960dc603f3103eb6207"
  - "repo:crates/hive-cli/src/usage_control.rs#fn:effective_policy_digest#sha256:51c32a276afc7222853f8d97c9061b336b68a3ee473dd5c72b3e4ff71fc401bd"
  - "repo:crates/hive-cli/src/usage_control.rs#fn:enforce_captured_inner#sha256:fdf9a1e086ed1bdd0baebfe5645cf72323af8ae90385bac456024c03ef72efe0"
  - "repo:crates/hive-cli/src/user_install.rs#fn:historical_user_files#sha256:6086af0fb3452c80a040592acf64be9f555ba5293d411f49ef2f8bf42d1bdbbc"
  - "repo:crates/hive-projection/src/lib.rs#sha256:eaed2b8cf3035bcd229e5c69fee2bd64bdc421be1133a209c341200a3f47e513"
  - "repo:crates/hive-render/src/lib.rs#fn:historical_project_upgrade_candidate_in#sha256:9097888b561211ab262d470a8d437b9e1f22b46ac0c89dabf542c4fc77133323"
  - "repo:crates/hive-render/src/lib.rs#fn:normalize_project_skill_policy#sha256:295367ae57095a31a6395f0f36705cb13d5be7753f92c3103c2d354c60887e35"
  - "repo:crates/hive-render/src/lib.rs#fn:project_upgrade_candidate_impl#sha256:31343a7be38268a6aea530d88626944dfc911700abffa0b6e301142dcaab6aab"
  - "repo:docs/guides/installed-usage-guard.md#sha256:2386c898fd9707815d9f844209e7447d9382b680db95369dd7da24d80aed32c3"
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
- Usage halt: 정책 digest 결합과 threshold 변경 때 same-session 재검사. `0.17.0`에서 제거
