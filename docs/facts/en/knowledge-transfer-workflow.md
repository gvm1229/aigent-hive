---
schema_version: 1
pair_id: knowledge-transfer-workflow
topic_slug: knowledge-transfer-workflow
language: en
counterpart: ../ko/knowledge-transfer-workflow.md
title: "Knowledge transfer workflow"
summary: "Single and multi-bundle imports bind exact inputs, destination bytes, review decisions, and optional vector deferral."
tags: [knowledge, portability]
aliases: []
sources:
  - "repo:crates/hive-cli/src/knowledge.rs#fn:run_transfer_import#sha256:4a4b4e799f74136fea7f60cf6f1a7c95ae62976c0367a9ec3065e9b1ab78e362"
  - "repo:crates/hive-cli/src/knowledge.rs#fn:run_transfer_merge#sha256:2404d2e1cd65fcd86f2fdab0ee526dfdc18274b00030099472a30ca9b6345fbc"
  - "repo:crates/hive-cli/src/knowledge_transfer.rs#sha256:d1a6df6babfbed54b46bb505889921a30fe86fd14fbd4cc0230d51bf7a99de92"
  - "repo:crates/hive-wiki/src/bundle_store.rs#sha256:4f1b2bae5fa79c2dd2bd8c3035c20df3802e6dc931db9211e31c1ae2e4e51f62"
  - "repo:docs/guides/knowledge-transfer.md#sha256:fddc8a5fe9061be13edb3258b3b33c2c52f0d47f53d526d7cbfc9ae86bbe180d"
  - "repo:harness/skills/knowledge-manage/references/transfer.md#sha256:1a8315441461c1ee2c5d84a9a7a46a6d1ca3aa818b4886b78b7061f939953eca"
links: [global-knowledge-bundle-transfer, knowledge-storage]
reviewed_revision: "git:2c804e7809832adcdd9cba8ec1cfd8f4e0bffb6e"
status: active
---

# Knowledge transfer workflow

`knowledge-transfer` moves existing Markdown through `.hivekb`; `knowledge-scan` extracts new knowledge. Multi-bundle preview removes exact duplicates and returns input digests, semantic candidates, and same-path variants. Reviewed `separate`, `equivalent`, or `choose` binds one canonical apply. Collapsed and unselected Wiki originals remain portable merge provenance outside active search. Private collections remain detached until authorized attachment. FTS and optional vector decisions remain separate from canonical transfer.
