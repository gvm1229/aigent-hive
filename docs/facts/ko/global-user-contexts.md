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
  - "repo:README.md#sha256:dc2c1e084950d1e629f2b29474c27db397fcc8cb98819c2b62a4de3469353583"
  - "repo:crates/hive-cli/src/user_setup.rs#sha256:9d3de31a717c425ac0b1897e193bd28517a5957955b279104cd270d9d2340b40"
  - "repo:harness/skills/user-setup/SKILL.md#sha256:f8a6a0fd934528e28459007ec17804d12096e341ba015a3c2b59aa19c3bf8c6a"
  - "repo:harness/user-setup/catalog.yml#sha256:d72b7ef45b95e9ec168d058910c9849ebf27c505727e6288941baf8410995ec9"
  - "repo:schemas/user-setup.schema.json#sha256:d177fd410659860ec4947190393d342abb7678933e332067fcc6a8c06d9853af"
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
