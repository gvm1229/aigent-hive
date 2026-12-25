---
schema_version: 1
pair_id: knowledge-cross-project-access
topic_slug: knowledge-cross-project-access
language: ko
counterpart: ../en/knowledge-cross-project-access.md
title: "명시 프로젝트 간 지식 접근"
summary: "자동 조회 격리, 명시 collection 직접 조회, 검토된 일반 지식의 수입 시 자동 승격"
tags: [collection, knowledge, promotion, retrieval, v0-9-3]
aliases: ["자동 지식 승격", "프로젝트 간 지식"]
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

# 명시 프로젝트 간 지식 접근

Project A의 자동 조회 범위: A·`user-root`·검증된 shared 지식. Project B의 비공유 지식 혼입 없음.

사용자가 Project B 또는 unique collection alias를 명시한 경우: Hive의 fail-closed 해석 뒤 B
collection 직접 조회. 결과 범위: A·`user-root`·무관한 shared collection 제외. Confidential 지식:
exact query authorization 유지.

명시 applicability를 갖춘 검토된 safe-general decision·convention·workflow: scan apply와 rescan
maintenance 중 자동 승격. source provenance·promotion status 보존, source evidence 변경 시 파생
shared claim 무효화. 조회 시점 승격 0건.
