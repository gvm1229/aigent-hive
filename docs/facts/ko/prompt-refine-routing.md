---
schema_version: 1
pair_id: prompt-refine-routing
topic_slug: prompt-refine-routing
language: ko
counterpart: ../en/prompt-refine-routing.md
title: "Prompt refine 승인 routing"
summary: "명시적 프롬프트 작성과 일반 작업의 조사·계속 진행 경계 분리."
tags: [prompt, routing, skill]
aliases: ["Prompt approval gate"]
sources:
  - "repo:crates/hive-cli/src/user_directives.rs#sha256:531030171abb0156b3360a2850d3a648e2c8182db95587e6be4cf541d0a5dabc"
  - "repo:crates/hive-projection/src/lib.rs#sha256:b507a71b1f600ff3caeedd641efd263101de3084c853724dd213a6a9a557147b"
  - "repo:harness/skills/prompt-refine/SKILL.md#sha256:afadf3bbd2f51b79e49ac028fc0d72c88ee9187df31c263ffec120bdc6f5d475"
links: [orchestration-ownership, skill-routing]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# 프롬프트 작성과 작업 실행 경계

명시적 프롬프트 작성 요청: `refine-only`, 결과 전달로 완료. `awaiting-approval`은 이후 실행에만 적용.
작성 문자열의 지문 계산 허용, 프로젝트 검사·쓰기·기억 저장·작업 실행 제외.
실행 권한: 같은 요청의 실행 지시 또는 정확한 후속 승인.

모호한 일반 작업: `RunWork`와 호스트 기본 경로, Skill 자동 활성화 없음. 받을 때 확인(OV170-076 S20)은 의심·불명확한 뜻을 질문.
0.17.0부터 이전 결정을 뒤집는 듯한 요청도 바꾸기 전에 질문. 승인된 조사는 지속. 프롬프트 분류 hook 없음.
