---
schema_version: 1
pair_id: knowledge-transfer-workflow
topic_slug: knowledge-transfer-workflow
language: ko
counterpart: ../en/knowledge-transfer-workflow.md
title: "컴퓨터 간 지식 이전 흐름"
summary: "단일·여러 묶음의 입력·대상·검토 지문과 벡터 지연 선택을 보존하는 지식 이전"
tags: [knowledge, portability]
aliases: []
sources:
  - "repo:crates/hive-cli/src/knowledge.rs#fn:run_transfer_import#sha256:4a4b4e799f74136fea7f60cf6f1a7c95ae62976c0367a9ec3065e9b1ab78e362"
  - "repo:crates/hive-cli/src/knowledge.rs#fn:run_transfer_merge#sha256:2404d2e1cd65fcd86f2fdab0ee526dfdc18274b00030099472a30ca9b6345fbc"
  - "repo:crates/hive-cli/src/knowledge_transfer.rs#sha256:d1a6df6babfbed54b46bb505889921a30fe86fd14fbd4cc0230d51bf7a99de92"
  - "repo:crates/hive-wiki/src/bundle_store.rs#sha256:b8902826fd78f5bc141e3ad0a0550d8a445b3395c3ff042cef58d1b1b4e285b5"
  - "repo:docs/guides/knowledge-transfer.md#sha256:870be22a5fe090bdf6435ce311588a433c262e5d13d19e629fa7b7c1b19f3a28"
  - "repo:harness/skills/knowledge-manage/references/transfer.md#sha256:1a8315441461c1ee2c5d84a9a7a46a6d1ca3aa818b4886b78b7061f939953eca"
links: [global-knowledge-bundle-transfer, knowledge-storage]
reviewed_revision: "git:2c804e7809832adcdd9cba8ec1cfd8f4e0bffb6e"
status: active
---

# 컴퓨터 간 지식 이전 흐름

기존 Markdown 이전은 `knowledge-transfer`, 새 지식 추출은 `knowledge-scan` 소유. 여러 묶음 미리 보기: 같은 바이트 자동 중복 정리, 입력 지문·의미 후보·같은 경로 수정본 반환. 활성 host 검토의 `separate`·`equivalent`·`choose` 결정은 한 번의 정본 적용에 연결. 통합·미선택 Wiki 원본은 활성 검색 밖의 이식 가능한 merge provenance 보존. 비공개 모음은 승인 연결 전 분리 보관. FTS와 선택형 벡터 결정은 정본 이전과 분리.
