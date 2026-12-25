---
schema_version: 1
pair_id: korean-language-core-0-10
topic_slug: korean-language-core-0-10
language: ko
counterpart: ../en/korean-language-core-0-10.md
title: "0.10.0 한국어 언어 core"
summary: "고정 im-not-ai 파생 rule pack·결정적 보존 gate·host-owned 국소 rewrite·humanize-kor·승인형 pack rollback 기반 한국어 언어 core"
tags: [korean, language, skill, v0-10]
aliases: ["Korean output gate", "humanize-kor"]
sources:
  - "repo:.github/workflows/public-test-acceptance.yml#sha256:83d1c1e3f50b5e3c6344c91eb2fdbe979e5bcb611d1050d621ea852b0aeb933c"
  - "repo:crates/hive-core/src/korean.rs#sha256:bb575d5e73f1567755656c7e6be98cca871416a052e83e920d95b91e77186188"
  - "repo:docs/architecture/korean-language-core.md#sha256:20e44390a0f608f24c2403c3af42ca4077310f94381048713a78a0ac24805a55"
  - "repo:docs/archive/plans/korean-language-core-0.10.0.md#sha256:d84549268a83748e23da88c1e9c1d51163776e9511b258feb2b79c3318239e09"
  - "repo:harness/language-packs/im-not-ai/2.3.2/manifest.json#sha256:50e8bec5fb4c7a479f9e0800f262d49c3e01258ba3c7b9066aab65ba3f7ca34e"
  - "repo:harness/skills/humanize-kor/SKILL.md#sha256:9b3bab28585b5682de4c5b47f26603bd3c51ae6ab3b4915f615ec4663cbfc162"
  - "repo:scripts/qualify-korean-public-test.py#sha256:3263e0ac4802da9f499937524b2159cf65e6f071f916cc1a611ce7cdede52224"
links: [language-consistency, public-skill-identity, v0-10-product-scope]
reviewed_revision: "git:1b691561aa96be60b3ca6c3af7ebe0997f42226f"
status: active
---

# `0.10.0` 한국어 언어 core

- 다섯 검사 유형과 `humanize-kor`: 대상의 검증된 활성 언어 팩 공통 사용
- 규칙 구조·보호 구간·변경률·부정 문맥 검사, 전체 의미 동등성은 호스트의 별도 검토 대상
- 호스트 소유 윤문·자동 재시도 최대 1회·실패 시 정확한 원문 보존
- 고정 `im-not-ai 2.3.2`: 승인형 단계별 활성화·복원 대상 해시 검사·현재 팩 손상 복구
- Windows·macOS·Linux 공개 수용: 기록된 자료의 동작 근거이며 모든 미래 문장의 품질 보장 아님
