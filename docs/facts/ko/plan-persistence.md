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
  - "repo:.agents/directives/04-documentation-state.md#sha256:715c005a7e7a7efe022f5215ba8c8d33b6066bbc2193bdb18ec8a0bb32b98851"
  - "repo:.agents/directives/references/planning-contract.md#sha256:2feef974c98619edade9f42d3700155479dfee8838dd6a76242726165c69ec58"
  - "repo:docs/plans/README.md#sha256:92ade385fccf02a8a30cc13030131f65488bc06b1d503195f9c1cf4559817faf"
  - "repo:harness/template/AGENTS.md.jinja#sha256:fe7f06cc88b566a9ab1ef2919d8ca43830aa963a98208c084c56b5c12f26c864"
links: [automated-user-handoff, source-development]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# 계획 Markdown 정본

여러 세션에 걸치거나 사용자가 검토할 계획: canonical Markdown 기록. 예외: 명시적 opt-out이
있고 별도 durability 의무가 없는 경우. 짧은 작업: 대화의 할 일 목록(유지관리자 2026-12-23).
이 소스 저장소: 지침 `04` 유지. Session 출력: 저장 계획의 일대일 복제 금지,
간결한 요약·경로 또는 extensive review용 경로만 제공. 완료 기준: source·consumer
guidance 일치와 projection 시험. 요청 배경: 긴 계획 전문의 session 중복 방지. `PLAN.md` revision: 단조 증가 정수 변경 횟수. 과거 `1.99` 뒤
`2.00`: 새 계획 세대 아닌 99번째 뒤 100번째 변경 표기.
