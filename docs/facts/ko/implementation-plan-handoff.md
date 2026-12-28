---
schema_version: 1
pair_id: implementation-plan-handoff
topic_slug: implementation-plan-handoff
language: ko
counterpart: ../en/implementation-plan-handoff.md
title: "구현 계획 인계"
summary: "다른 모델의 구현 전에 계획자가 중요한 설계 선택을 확정하는 소스 작업 규칙"
tags: [directives, planning]
aliases: []
sources:
  - "repo:.agents/directives/references/planning-contract.md#sha256:e84438505d3096a29f2df0ac0002ec9cc816620442e5dbf7b37854d970011e0b"
links: [agent-directive-ownership, plan-persistence]
reviewed_revision: "git:453bda5786f55a11c6e2c03a88bcb13bce5171ac"
status: active
---

# 구현 계획 인계

- 계획자의 대화·추론 능력을 공유하지 않는 구현자를 위한 자기완결적인 계획
- 파일·함수·설계 결정·수정 순서·자료/오류/호환성·검증·복구 조건 명시
- 중요한 설계 불일치는 종속 편집 전에 계획자에게 반환, 독립적인 계획 단계는 계속 진행
- 구현자는 저장된 계획만 읽는 방식
- 큰 기능(제품 PR 여러 개, 새로 저장·동기화하는 자료) 설계 전 한 장으로 유지관리자에게 질문: 가장 단순한 방법, 그 문제, 대안 최대 2개, 규모와 시간
- Hive 소스 개발 규칙이며 설치된 소비자 지침의 변경과 구분
