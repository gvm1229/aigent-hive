---
schema_version: 1
pair_id: knowledge-cross-project-access
topic_slug: knowledge-cross-project-access
language: en
counterpart: ../ko/knowledge-cross-project-access.md
title: "Explicit Cross-Project Knowledge Access"
summary: "Automatic retrieval stays isolated; explicit collection retrieval is direct; reviewed safe-general scan claims are promoted during apply."
tags: [collection, knowledge, promotion, retrieval, v0-9-3]
aliases: ["Automatic knowledge promotion", "Cross-project knowledge"]
sources:
  - "repo:crates/hive-cli/src/knowledge.rs#fn:derive_retrieval_collection_authority#sha256:6429823e8be69ad6a0be9ca09723e49b1d65d993a0951829d979652620a3a3ba"
  - "repo:crates/hive-cli/src/knowledge.rs#fn:resolve_collection_reference#sha256:eaa2bf54adac89990a8aaf7c394bdec87dd0d33d3bc52258bddd0cc70b0e5787"
  - "repo:crates/hive-cli/src/knowledge.rs#fn:run_scan#sha256:11d8600e34dff80fc8e5f95e9c42f96dced081c4f0d7298d50e05c196aa369a3"
  - "repo:crates/hive-cli/src/knowledge/retrieve.rs#sha256:640c1095dca088e5ab717f17406085429d9125cdf6e4815d457e914256d4a354"
  - "repo:crates/hive-wiki/src/rag.rs#sha256:c0954e64efc99f7856f15995c0b3b2cb8bae005eee8e615034da7c095a68bb7e"
  - "repo:crates/hive-wiki/src/store.rs#fn:auto_promote_reviewed_scan_claims_atomic#sha256:d11d8eb6786dbac63ec5ce1685f3ac2881fc3aefa1c309d6a1192591eff5c108"
  - "repo:crates/hive-wiki/src/store.rs#fn:invalidate_promoted_claims_for_source#sha256:f947dff93fc527e6e02538e3c3fea593f6874a112f62aa6c06a312db40da0fa3"
  - "repo:crates/hive-wiki/src/store.rs#fn:retrieve#sha256:42cd28e1cadea3e030ecb5959a5618906496d4af44cd807beedec2bf1c76589e"
  - "repo:crates/hive-wiki/src/store/freshness.rs#sha256:aaea806d5543632cf6ebf6c9faee349e6d67a97f9b8c8bd753bd0da9e02582b7"
  - "repo:harness/skills/knowledge-capture/references/scan.md#sha256:98c25cae1177c35202944996aa09486e1de2bdadd35eaeb15b0c9fe276ee1117"
  - "repo:harness/skills/knowledge-recall/SKILL.md#sha256:70d92748489ef7af15631411fa265e8c6ac35e9f90c7c6db5e1e6704f2c826a5"
links: [global-knowledge-rag, knowledge-portability-scan, shared-index]
reviewed_revision: "git:2c804e7809832adcdd9cba8ec1cfd8f4e0bffb6e"
status: active
---

# Explicit Cross-Project Knowledge Access

Automatic retrieval in Project A uses only A, `user-root`, and verified shared knowledge. It
does not include Project B private knowledge.

When the user explicitly names Project B or a unique collection alias, Hive resolves that
reference fail-closed and queries B directly. The result excludes A, `user-root`, and unrelated
shared collections. Confidential content retains its exact-query authorization requirement.

Reviewed safe-general decisions, conventions, and workflows with explicit applicability are
promoted automatically during scan apply and rescan maintenance. The transaction records source
provenance and promotion status; stale source evidence invalidates its derived shared claim.
Retrieval never causes promotion.
