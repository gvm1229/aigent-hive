---
schema_version: 1
pair_id: source-graph-public-qualification
topic_slug: source-graph-public-qualification
language: en
counterpart: ../ko/source-graph-public-qualification.md
title: "Source Graph Public Qualification"
summary: "The 0.10.0 source graph combines source Wiki FTS with grounded Markdown edges and gates release candidates with 30 exact and 30 relationship questions."
tags: [graph, knowledge, qualification, v0-10]
aliases: ["source graph acceptance", "source relationship qualification"]
sources:
  - "repo:.github/workflows/release.yml#sha256:2ca38d9eac4b31b8d8f58ecac5db27700d7eb78f3d87c1375f4a45f9c07ac156"
  - "repo:crates/hive-cli/src/knowledge.rs#fn:fts_hit_ids#sha256:a02c6630ca27778e57eb401057dd880c830b08c3969d8b4fda87773cb112221a"
  - "repo:crates/hive-cli/src/knowledge.rs#fn:run_graph#sha256:0b14cfa299b13d3ae8079100be310eec8218b9490b7439be8fdcf0970f527e8d"
  - "repo:crates/hive-cli/src/knowledge.rs#fn:run_source_graph#sha256:24125410484657c12696c964749b4156e483fbf56f3ef95d0acb034976c75df7"
  - "repo:crates/hive-wiki/src/source.rs#sha256:d0403f7114746f48c10ad49dfef541ff9f753f3701eedae9c0be56ee8e5485ca"
  - "repo:scripts/qualify-source-graph.py#sha256:40f4f9d6768a18361da468c82b83b2bb493dfb398626e56124757f7d0f2dd9cd"
links: [graphify-0-10-adoption, hybrid-vector-search-0-10]
reviewed_revision: "git:2c804e7809832adcdd9cba8ec1cfd8f4e0bffb6e"
status: active
---

# Source Graph Public Qualification

`hive source-wiki graph` keeps source relations under `.agents/work`, joins an English FTS hit
to bounded `EXTRACTED` edges, and leaves canonical fact bytes unchanged. Every numbered release
candidate runs the shipped target binary against 30 exact and 30 relationship questions. The
gate requires exact Recall@10 of 100%, grounded relationship Recall@10 of at least 90%, cold CLI
p95 at most two seconds, and no provider API, API key, or query log use.
Fixed questions use same-revision facts and cited files in a disposable snapshot, never
historical executables. Current index, graph and lint are checked separately. Both fact trees
must stay unchanged and both lint reports must have zero errors and warnings.
