---
schema_version: 1
pair_id: agent-autonomous-continuation
topic_slug: agent-autonomous-continuation
language: ko
counterpart: ../en/agent-autonomous-continuation.md
title: "Agent 자율 실행 지속"
summary: "사용량 소진 확인 우선, 정상 사용량에서 독립 작업 지속과 안정판 명시 승인"
tags: [agent, completion, regression]
aliases: ["성급한 작업 종료 방지"]
sources:
  - "repo:.agents/directives/01-behavior.md#sha256:5696381c97edd33d9928fee585ead360cd2584848283871ad4b9f4fa15160680"
  - "repo:AGENTS.md#sha256:abb23f07b94040bdd5b258c586aa83189eae6d5ea31daf57890469365b71e504"
  - "repo:crates/hive-cli/src/user_directives.rs#sha256:de09f363a4c16c429ae7689f8e1a280045ddf3c30e8c1d2e10227be7c796581d"
  - "repo:crates/hive-cli/src/user_install.rs#fn:render_user_guidance#sha256:08be71e48aa73b2a6d20ce6be49bba9c80422db5d5b58d23ae1488e9b678070c"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:render_user_directive#sha256:3681d52b52f8a4e7ed02a8d3ffa379cd539545c5f6436c4e3870728ce59a922b"
  - "repo:crates/hive-render/src/lib.rs#fn:render_agents_marker#sha256:5bd5f9c94d5d395b806931b2a3bcf54eb21a05b8a9d0b2adcbf9c8bbec022b55"
  - "repo:harness/directives/00-project-harness.md#sha256:2709b9210f7b208c6cdc0ce2797c630cd98cc26bc214aecaa417af54315ffc34"
  - "repo:harness/skills/usage-monitor/references/control.md#sha256:1bb3b15d607b2c3cfac134ffb9a1f485e1765df671f1226aac659bee1a9b424d"
  - "repo:harness/template/AGENTS.md.jinja#sha256:fe7f06cc88b566a9ab1ef2919d8ca43830aa963a98208c084c56b5c12f26c864"
  - "repo:tests/conformance/contracts/test_static_contracts.py#sha256:0a9a9f0841431332d6d77a2a2bf2e2d458976626493925e2f1291365f5420528"
links: [automated-user-handoff, source-development, steering-preservation]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# Agent 자율 실행 지속

- source·소비자 Agent 공통 지속 범위: 독립 조사·수정·검증·commit·허용된 push·CI 관찰·승인된 게시 작업
- 일부 host·fixture·외부 증거 결손: 해당 criterion 기록과 독립 작업 지속
- 전체 Goal·task `blocked`: 독립 Agent 소유 criterion `0건` closure 뒤 가능
- 안정판 tag·protected branch 통합·게시·설치: 현재 요청 안 버전명 포함 명시 승인 전 금지

사용량 소진 확인은 작업 지속·종료 정리보다 우선. 그 뒤 짧은 안내만 허용, 체크포인트·지식 저장·검사·Git·정리·인계 도구는 새 요청의 정상 사용량 확인 뒤로 연기.
