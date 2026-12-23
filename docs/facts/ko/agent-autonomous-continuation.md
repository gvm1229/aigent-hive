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
  - "repo:AGENTS.md#sha256:85b11c085ad1d628f31a034144c3dd5ab78080decff76f1d1473fd0a71730a41"
  - "repo:crates/hive-cli/src/user_directives.rs#sha256:f6c718e119b5589f14bf469db0d6ece92e0a58aa6a3395f2659ecff7ff9f0b7d"
  - "repo:crates/hive-cli/src/user_install.rs#fn:render_user_guidance#sha256:e439cd04eb43986f09381999012ab83151b3fdaa0602ce6d9c2d69fd2a23e07a"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:render_user_directive#sha256:c8b8714010dc8fb30ea10a51069b12dda8cc134927e102900e933938c29e763d"
  - "repo:crates/hive-render/src/lib.rs#fn:render_agents_marker#sha256:3672c1d1765215c5f9caf0064565a74aa9c199a71ef8b42f1e5fd79b05880875"
  - "repo:harness/directives/00-project-harness.md#sha256:5a49919ed8210942709fbb5364c62c887bb0ea69a78fc74b01808d94b9c7ca58"
  - "repo:harness/skills/usage-guard/references/control.md#sha256:d8762f1d4ea96d7ee0e71eb9eb6922d37d7f28e474f32d8f9a44524966a2a0b1"
  - "repo:harness/template/AGENTS.md.jinja#sha256:fe7f06cc88b566a9ab1ef2919d8ca43830aa963a98208c084c56b5c12f26c864"
  - "repo:tests/conformance/contracts/test_static_contracts.py#sha256:29a5be0977d67424fae7dea40b404dc0c6211cf85cc274ac8d70fe16bd4a8b87"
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
