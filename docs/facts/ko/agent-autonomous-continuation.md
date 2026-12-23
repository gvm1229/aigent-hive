---
schema_version: 1
pair_id: agent-autonomous-continuation
topic_slug: agent-autonomous-continuation
language: ko
counterpart: ../en/agent-autonomous-continuation.md
title: "Agent 자율 실행 지속"
summary: "사용량 차단 우선, 정상 사용량에서 독립 작업 지속과 안정판 명시 승인"
tags: [agent, completion, regression]
aliases: ["성급한 작업 종료 방지"]
sources:
  - "repo:.agents/directives/01-behavior.md#sha256:f0e3e1b8bfdb01097a5ce9d3bb3dd0be7289ab97847e3c7883e758b11183fcd0"
  - "repo:AGENTS.md#sha256:1478220b7a6a1bc975c3601dcb5cacecf31b6a8135ab2e53302a444aef294706"
  - "repo:crates/hive-cli/src/user_directives.rs#sha256:7105037fe778192405a5476d87e26926bf0a4a4464640a42f862c43e5fb84dd6"
  - "repo:crates/hive-cli/src/user_install.rs#fn:render_user_guidance#sha256:a748e1321ffacf28ec32e3152e98806b8b60a8e57b51f7ae9b0d0d93e905e01e"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:render_user_directive#sha256:c8b8714010dc8fb30ea10a51069b12dda8cc134927e102900e933938c29e763d"
  - "repo:crates/hive-render/src/lib.rs#fn:render_agents_marker#sha256:3672c1d1765215c5f9caf0064565a74aa9c199a71ef8b42f1e5fd79b05880875"
  - "repo:harness/directives/00-project-harness.md#sha256:c459a59e956b03af64026d56534bbcddb1787b8c2e411eab9b3df5f67fe9e782"
  - "repo:harness/skills/usage-guard/references/control.md#sha256:d8762f1d4ea96d7ee0e71eb9eb6922d37d7f28e474f32d8f9a44524966a2a0b1"
  - "repo:harness/template/AGENTS.md.jinja#sha256:fe7f06cc88b566a9ab1ef2919d8ca43830aa963a98208c084c56b5c12f26c864"
  - "repo:tests/conformance/contracts/test_static_contracts.py#sha256:f61e2346153593f4a98cf79e29dea3f7061490c535624a7a53a648c236434d20"
links: [automated-user-handoff, source-development, steering-preservation]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# Agent 자율 실행 지속

- source·소비자 Agent 공통 지속 범위: 독립 조사·수정·검증·commit·허용된 push·CI 관찰·승인된 게시 작업
- 일부 host·fixture·외부 증거 결손: 해당 criterion 기록과 독립 작업 지속
- 전체 Goal·task `blocked`: 독립 Agent 소유 criterion `0건` closure 뒤 가능
- 안정판 tag·protected branch 통합·게시·설치: 현재 요청 안 버전명 포함 명시 승인 전 금지

사용량 차단은 작업 지속·종료 정리보다 우선. 소진 확인 뒤 짧은 중단 안내만 허용, 체크포인트·지식 저장·검사·Git·정리·인계 도구는 새 요청의 정상 사용량 확인 뒤로 연기.
