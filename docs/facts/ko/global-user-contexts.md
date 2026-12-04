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
  - "repo:README.md#sha256:1931d6cd4aa432347e6b08d9caed505ee5a0c684398a08e4f9c710ed514e79d0"
  - "repo:crates/hive-cli/src/user_setup.rs#sha256:6f2b0a65a34821630ed860b3a63cb84c37344d269817460df32b7b7f06e24801"
  - "repo:harness/skills/user-setup/SKILL.md#sha256:c766b4c74ad712a8a84c101db7cea358dddbd93e21d2b5a72e056ba677a9532f"
  - "repo:harness/user-setup/catalog.yml#sha256:e1827279bb1021ca44a14d543d733b142be8c3a11462893a10405f0d683cf7f0"
  - "repo:schemas/user-setup.schema.json#sha256:4512fd486cee98122ad6f539fd670f5a29c5aa0dd0f8a7824ab24e138a1b3404"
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
