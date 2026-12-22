---
schema_version: 1
pair_id: response-language-line
topic_slug: response-language-line
language: ko
counterpart: ../en/response-language-line.md
title: "저장된 응답 언어 매 요청 상기"
summary: "요청마다와 압축 뒤에 저장된 응답 언어를 맨 앞 한 줄로 상기."
tags: [hooks, policy]
aliases: ["interface_language", "응답 언어"]
sources:
  - "repo:crates/hive-cli/src/knowledge/prompt_context.rs#fn:prompt_context_traced_for_host#sha256:3f72e52fca18f97cc5c95a99c56110949e63db49532377d4d85667cf09e43753"
  - "repo:crates/hive-cli/src/knowledge/rule_reminder.rs#fn:response_language_line#sha256:9cee59d451731840d8afc3ce9af2ddee9acbe283d0aa3ef216a7f5d76723e32c"
links: [pinned-rules-every-prompt]
reviewed_revision: "git:80e285e1d378fa36b036890a89c92659a6c7b9f7"
status: active
---

# 저장된 응답 언어 매 요청 상기

- 0.17.0부터 요청마다 훅(`hive knowledge prompt-context`, Claude·Antigravity)과 Claude 압축 뒤 상기의 첫 줄에 저장된 `interface_language`와 다른 언어 메시지의 영향이 없다는 안내 표시
- 검색 결과가 없거나 Wiki가 꺼져도 출력. 사용자 설정을 읽지 못하면 줄 없음
- 200바이트 미만. `HIVE_RULE_REMINDER=off`로 줄 끄기, `HIVE_KNOWLEDGE_PROMPT_CONTEXT=off`로 요청마다 훅 전체 끄기
- Codex는 해당 훅이 없어 미적용
