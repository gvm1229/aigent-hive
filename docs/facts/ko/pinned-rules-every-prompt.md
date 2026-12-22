---
schema_version: 1
pair_id: pinned-rules-every-prompt
topic_slug: pinned-rules-every-prompt
language: ko
counterpart: ../en/pinned-rules-every-prompt.md
title: "고정 규칙 매 요청 전달"
summary: "요청마다 전역과 현재 프로젝트의 고정 규칙을 검색 결과와 관계없이 함께 전달."
tags: [hooks, knowledge, policy]
aliases: ["--pin yes", "고정 규칙"]
sources:
  - "repo:crates/hive-cli/src/knowledge/lifetime.rs#sha256:c6c157e69c783bc0d2c3fe861d0ed0900caa496d12af0ac82b66de31e81c0fa6"
  - "repo:crates/hive-cli/src/knowledge/prompt_context.rs#sha256:5aa834213928d60d45690fdfa988aff787095a2d650676558faaf4f9a919347c"
  - "repo:crates/hive-cli/src/knowledge/rule_reminder.rs#sha256:02cdf06d8ced4f6fd7c52cd0146ae99d40e289e7579ed271aa2ad04b9a193302"
  - "repo:crates/hive-wiki/src/store.rs#fn:load_collection_claims#sha256:cfcb9da5f0c5a6569f55c522a50107dfc60c49f9fcc549c6f5c5a16bc2dffa64"
links: [remember-scope-required]
reviewed_revision: "git:40d8140c0b35ac36a6a0630fc8ca551e8ed597a7"
status: active
---

# 고정 규칙 매 요청 전달

- 0.17.0부터 요청마다 훅(`hive knowledge prompt-context`)이 전역과 세션 폴더의 가장 가까운 등록 프로젝트(하위 폴더·worktree·소스 저장소 포함)의 고정 규칙(`--pin yes`)을 검색 결과 앞에 추가
- 검색 결과가 없어도 전달, 같은 사실은 한 번만 표시. 질문 직전·압축 뒤 상기도 같은 목록
- 상한: 컬렉션마다 5개·600바이트, 프로젝트 컬렉션 3개. `HIVE_KNOWLEDGE_PROMPT_CONTEXT=off`로 끄기
