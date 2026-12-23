---
schema_version: 1
pair_id: graphify-0-10-adoption
topic_slug: graphify-0-10-adoption
language: ko
counterpart: ../en/graphify-0-10-adoption.md
title: "Graphify 0.10 도입 판정"
summary: "0.10.0의 Hive-native Markdown 관계 graph·선택형 Graphify full-rebuild code-only adapter 승인과 전면 Graphify 지식 graph 제외."
tags: [graphify, knowledge, security, v0-10]
aliases: ["Graphify 도입", "knowledge graph 판정"]
sources:
  - "repo:docs/archive/plans/knowledge-relationship-graph-0.10.0.md#sha256:f6efdd74ccfa6e9bbe2b675dde40b3c70b7dfa1b3f36cb0833c5bc65f0c52b90"
  - "repo:docs/archive/plans/backlog/graphify-knowledge-graph.md#sha256:59f0ad7c79e74760ff1c2940f373c861139ef64b96f11e152609bf965b6a8b7b"
  - "repo:docs/research/ai-learning-hive-application-candidates-2026-08-21.md#sha256:14eb21209b147e7ca9947eae8afb09c059d53aedf353c1802620bf8bf4cc0038"
  - "repo:docs/research/graphify-0.10-feasibility.md#sha256:35263777b532e3d1d4ad8c0e8702ec298cc39331d99a2892deef22229e59c6f7"
links: [global-knowledge-rag, knowledge-storage, shared-index]
reviewed_revision: "git:e91331b5a498484c8abde81fe0989df1bccf8ea6"
status: active
---

# Graphify 0.10 도입 판정

- Graphify `0.9.47` 확인: 반복 전체 구조 graph 생성과 작은 Windows 조회 성능 통과
- 하드 게이트 실패: 같은 자료의 증분 갱신·전체 재생성 결과 불일치, 단일 upstream
  global graph의 collection 공개 범위 격리 부재
- 전면 지식 graph: `0.10.0` 범위 제외
- 승인 범위: Hive-native Markdown 관계 graph와 Graphify full-rebuild code-only adapter
- 구현: Exact consent·세 target wheel lock·code-only receipt·grounded locator·atomic activation·native fallback
- 세 운영체제 공개 수용: KRG10-016 완료, 당시 코드 전용 범위의 검증
- 2026-10-05 결정: 전체 지식 확장의 미완료 범위만 0.11.2의 GPH112-001–003으로 편입
