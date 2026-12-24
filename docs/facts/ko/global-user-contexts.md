---
schema_version: 1
pair_id: global-user-contexts
topic_slug: global-user-contexts
language: ko
counterpart: ../en/global-user-contexts.md
title: "전역 사용자 맥락"
summary: "Global setup의 복수 사용자 맥락: 배경 정보 전용, 한국어 product term 보존."
tags: [bootstrap, communication, onboarding]
aliases: ["사용자 맥락", "사용자 프로필"]
sources:
  - "repo:README.md#sha256:302b1be3e238ea40259f17f2ea2fc1e8f71c25387e23099e1cabdb01851a0fef"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:migrate_legacy_single_profile#sha256:6fdf8db3c341e166bbc40cbed15cbfc57ae7779181acc6b45c8e2c9495cd9783"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:render_user_directive#sha256:bc8c03d4c8316f3b1d01ee51007926de6c641045cbfb2701391487a01d036448"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:validate_user_profile#sha256:039e372b93170975ee6b9b1afc640597a9d0be341f385c9217d48be80fe576b9"
  - "repo:harness/skills/user-setup/SKILL.md#sha256:4ab2027757f52985fc76e55bb49378f6fe1160872a87c76398a4db737f3276f9"
  - "repo:harness/user-setup/catalog.yml#sha256:4df5019bdfc22b0356c72820cfb1665a920e7459cec65e9ca9f6b3df192ef60d"
  - "repo:schemas/user-setup.schema.json#sha256:e6ae2933e86bb89a75c07067731298d8085313cda5275f37e721f3d1e6d09769"
links: [global-onboarding, language-consistency]
reviewed_revision: "git:2c804e7809832adcdd9cba8ec1cfd8f4e0bffb6e"
status: active
---

# 전역 사용자 맥락

Global setup: 웹 개발·게임 개발·일반 지식 작업의 복수 조합과 선택형 짧은 설명 저장. 사용자 정보 전용;
project workflow·구현 선택·작업 우선순위·Skill 선택 결정 금지.

모든 built-in Skill 기본 활성화; 필요 시 개별 Skill toggle. Legacy single profile: 같은 context 이관.
Legacy custom profile: 원문 description 보존. Korean setup: `Skill`·`Wiki`·host name product term 유지,
`Skill → 기술` 번역 금지.
