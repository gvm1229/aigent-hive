---
schema_version: 1
pair_id: plan-persistence
topic_slug: plan-persistence
language: ko
counterpart: ../en/plan-persistence.md
title: "계획 Markdown 정본"
summary: "여러 세션에 걸치거나 사용자가 검토할 계획은 canonical Markdown, session 참조는 간결한 요약·경로."
tags: [documentation, plan, state]
aliases: ["Markdown plan authority"]
sources:
  - "repo:.agents/directives/04-documentation-state.md#sha256:be105e66c67e0e8c3c0af651e9161bbf587b7fbc58f4834a4cd81f328c24b280"
  - "repo:.agents/directives/references/planning-contract.md#sha256:2feef974c98619edade9f42d3700155479dfee8838dd6a76242726165c69ec58"
  - "repo:docs/plans/README.md#sha256:5af3d677937e72dc528e81a4ad86d050934193781b26847caaf48c74fdacb8ad"
  - "repo:harness/template/AGENTS.md.jinja#sha256:fe7f06cc88b566a9ab1ef2919d8ca43830aa963a98208c084c56b5c12f26c864"
links: [automated-user-handoff, source-development]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# 계획 Markdown 정본

여러 세션에 걸치거나 사용자가 검토할 계획: 현재 요청의 명시적 opt-out이 있고 별도 durability
의무가 없는 경우를 빼고 적절한 canonical Markdown 기록. 그보다 짧은 작업: 대화의 할 일 목록으로
충분(유지관리자 2026-12-23, 설치 사용자 지침). 이 소스 저장소의 계획 저장 범위: 지침 `04` 기준
유지. Session 출력: 저장 계획의 일대일 복제 금지,
간결한 요약·경로 또는 extensive review용 경로만 제공. 완료 기준: source·consumer
guidance 일치와 projection 시험. 요청 배경: 긴 계획 전문의 session 중복 없는
durable plan authority. `PLAN.md` revision: 단조 증가 정수 변경 횟수. 과거 `1.99` 뒤
`2.00`: 새 계획 세대 아닌 99번째 뒤 100번째 변경 표기.
