---
schema_version: 1
pair_id: source-graph-public-qualification
topic_slug: source-graph-public-qualification
language: ko
counterpart: ../en/source-graph-public-qualification.md
title: "Source graph 공개 자격 검증"
summary: "0.10.0 source graph의 Source Wiki FTS·근거 있는 Markdown edge 결합과 출시 후보별 직접 사실 30개·관계 질문 30개 검증."
tags: [graph, knowledge, qualification, v0-10]
aliases: ["source graph 수용", "source 관계 자격 검증"]
sources:
  - "repo:.github/workflows/release.yml#sha256:18c44204dff1dbdc0145097f86393aa56be685ff172c0478f8f074143a515ec6"
  - "repo:crates/hive-cli/src/knowledge.rs#fn:fts_hit_ids#sha256:a02c6630ca27778e57eb401057dd880c830b08c3969d8b4fda87773cb112221a"
  - "repo:crates/hive-cli/src/knowledge.rs#fn:run_graph#sha256:0b14cfa299b13d3ae8079100be310eec8218b9490b7439be8fdcf0970f527e8d"
  - "repo:crates/hive-cli/src/knowledge.rs#fn:run_source_graph#sha256:24125410484657c12696c964749b4156e483fbf56f3ef95d0acb034976c75df7"
  - "repo:crates/hive-wiki/src/source.rs#sha256:d0403f7114746f48c10ad49dfef541ff9f753f3701eedae9c0be56ee8e5485ca"
  - "repo:scripts/qualify-source-graph.py#sha256:2daaf0353865a009c188eb490d5d414b91f2276e4002ade3619e88ef4d99c391"
links: [graphify-0-10-adoption, hybrid-vector-search-0-10]
reviewed_revision: "git:2c804e7809832adcdd9cba8ec1cfd8f4e0bffb6e"
status: active
---

# Source graph 공개 자격 검증

- 공개 명령: `hive source-wiki graph`
- 결합 방식: 영어 FTS 검색 결과에서 최대 50개의 `EXTRACTED` 관계 edge 반환
- 저장 경계: source 파생 graph·Graphify 동의는 `.agents/work` 아래에만 저장
- 출시 후보 검증: 직접 사실 30개와 관계 질문 30개
- 통과 기준: 직접 사실 Recall@10 100%, 근거 관계 Recall@10 90% 이상, cold CLI p95 2초 이하
- 보존 기준: canonical fact byte 변경·provider API·API key·query log 모두 0건
- 고정 질문: 같은 시점의 사실·인용 파일을 임시 복원하고 현재 실행 파일로 검사
- 현재 정본: 색인·관계 그래프·문서 검사 별도 실행. 두 사실 집합 변경·오류·경고 0건
