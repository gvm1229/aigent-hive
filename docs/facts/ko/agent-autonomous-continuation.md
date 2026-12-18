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
  - "repo:.agents/directives/01-behavior.md#sha256:6c21a24e2876efcb2f27bda85d0d4d314f51d172caf1a3ebd3788d2433714f46"
  - "repo:AGENTS.md#sha256:0d23c92605d01cd59b768910bd2128c2cc5626295080e5d8dde2ec81fdfb0394"
  - "repo:crates/hive-cli/src/user_directives.rs#sha256:7105037fe778192405a5476d87e26926bf0a4a4464640a42f862c43e5fb84dd6"
  - "repo:crates/hive-cli/src/user_install.rs#sha256:41f559eab08e53695406dd91d082118cd0ddc1327270597bc15ee0e1662e7bf4"
  - "repo:crates/hive-cli/src/user_setup.rs#sha256:c722f782c617d84d495f2f3abb11956cc91d795b68ab539632f4a4e75edf3091"
  - "repo:crates/hive-render/src/lib.rs#sha256:6c5675a0a2c2f73da0fa6dbd3df28209a5485dbdc4e5279234567e2daac36f65"
  - "repo:harness/directives/00-project-harness.md#sha256:c459a59e956b03af64026d56534bbcddb1787b8c2e411eab9b3df5f67fe9e782"
  - "repo:harness/skills/usage-guard/references/control.md#sha256:9ab2dd937713c4bdb69b92f43e8d4dc5b0bbfda54fa172bf00fd83e17e641c7a"
  - "repo:harness/template/AGENTS.md.jinja#sha256:fe7f06cc88b566a9ab1ef2919d8ca43830aa963a98208c084c56b5c12f26c864"
  - "repo:tests/conformance/contracts/test_static_contracts.py#sha256:750b9dad2eb99d58e52812b7fd0c3e95d27f96bd65422c47c3ea010e1a8e9a46"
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
