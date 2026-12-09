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
  - "repo:README.md#sha256:e98888a6d041a17ade492478986aec25fa700484e21b825633a9fefc0a8e3079"
  - "repo:crates/hive-cli/src/user_setup.rs#sha256:9df25cdf0ec4b0ccd13b8839ba41233d6c36a7574312f54be89a488625f5fa47"
  - "repo:harness/skills/user-setup/SKILL.md#sha256:a1ff37ac4c6e7dcfbe2c536f385b80d4c58b03fb9506a1fe905acbe6f46fa15a"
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
