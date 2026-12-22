---
schema_version: 1
pair_id: simple-explanation-default
topic_slug: simple-explanation-default
language: ko
counterpart: ../en/simple-explanation-default.md
title: "쉬운 설명 기본값"
summary: "소스 에이전트와 설치 사용자 지침의 사용자 답변: 다섯 살 이해 수준, 문서: 실제 독자 기준, 핵심 기술 이름·정확성·한계 보존"
tags: [communication, guidance, projection]
aliases: ["구체적 예시", "쉬운 말 설명"]
sources:
  - "repo:.agents/directives/01-behavior.md#sha256:f0e3e1b8bfdb01097a5ce9d3bb3dd0be7289ab97847e3c7883e758b11183fcd0"
  - "repo:.agents/directives/08-human-documentation-style.md#sha256:cfee212ba41b174265bb51443a9234999442e20a759d76d67576e8b658435ffa"
  - "repo:crates/hive-cli/src/user_install.rs#fn:render_user_guidance#sha256:a748e1321ffacf28ec32e3152e98806b8b60a8e57b51f7ae9b0d0d93e905e01e"
  - "repo:docs/guidance-schema.md#sha256:54524541b87d5df23b19fa48eec6e65d24729059674bcef7d7e61fc26b413af4"
  - "repo:harness/template/AGENTS.md.jinja#sha256:fe7f06cc88b566a9ab1ef2919d8ca43830aa963a98208c084c56b5c12f26c864"
links: [language-consistency, verification-result-clarity]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# 쉬운 설명 기본값

첫 순서: 사용자가 보거나 조작할 파일, 설정·지식 영향, 안전한 다음 행동.
소스 에이전트와 설치 사용자 지침의 사용자 답변·설명: 배경지식 없이 이해할 쉬운 말, 짧은 문장, 목적 뒤 작동 이유와 과정.
`digest` 같은 핵심 용어는 첫 등장에 풀이. 필요한 비유·예시·단계·비교 활용, 아기 말투·분량 강제 금지.
수치·명령·조건·불확실성과 검증 한계 보존, 전송·저장 전 이해 가능성 확인.
문서와 제품 문구: 실제 독자에게 맞춘 작성(유지관리자 2026-12-23).
답변 정본 `01-behavior`, 문서 정본 `08`. 목록 항목별 한 줄, 독립 선택지 분리.
