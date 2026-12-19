---
schema_version: 1
pair_id: simple-explanation-default
topic_slug: simple-explanation-default
language: ko
counterpart: ../en/simple-explanation-default.md
title: "쉬운 설명 기본값"
summary: "소스 에이전트와 설치 사용자 지침의 대화·설명형 글: 다섯 살 이해 수준, 핵심 기술 이름·정확성·한계 보존"
tags: [communication, guidance, projection]
aliases: ["구체적 예시", "쉬운 말 설명"]
sources:
  - "repo:.agents/directives/01-behavior.md#sha256:6c21a24e2876efcb2f27bda85d0d4d314f51d172caf1a3ebd3788d2433714f46"
  - "repo:.agents/directives/08-human-documentation-style.md#sha256:f1e7452fd01c9c289092d1dae7299c120134c525a7092239961361a38e381bb0"
  - "repo:crates/hive-cli/src/user_install.rs#fn:render_user_guidance#sha256:871db8638a4b3851d9b779b8262ea89dc575c64fbc6fd49499f4eac254cd1b37"
  - "repo:docs/guidance-schema.md#sha256:eae385d284f448a27a5243d8e7846aa69d9568e0849d3457147fb814229416ad"
  - "repo:harness/template/AGENTS.md.jinja#sha256:fe7f06cc88b566a9ab1ef2919d8ca43830aa963a98208c084c56b5c12f26c864"
links: [language-consistency, verification-result-clarity]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# 쉬운 설명 기본값

첫 순서: 사용자가 보거나 조작할 파일, 설정·지식 영향, 안전한 다음 행동.
소스 에이전트와 설치 사용자 지침의 대화·가이드·블로그·보고서: 배경지식 없이 이해할 쉬운 말, 짧은 문장, 목적 뒤 작동 이유와 과정.
`digest` 같은 핵심 용어는 첫 등장에 풀이. 필요한 비유·예시·단계·비교 활용, 아기 말투·분량 강제 금지.
수치·명령·조건·불확실성과 검증 한계 보존, 전송·저장 전 이해 가능성 확인.
정본 `01-behavior`, 문서 `08`에서 참조. 목록 항목별 한 줄, 독립 선택지 분리.
