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
  - "repo:crates/hive-cli/src/knowledge.rs#sha256:da4b1cc567829c8f222e351c184aecc0ae8c7478b66fc3063c683aa989ecb304"
  - "repo:crates/hive-cli/src/knowledge/retrieve.rs#sha256:1b770d59087cf77a9547275491477b78427156af7ca15fae505c78845bc3d129"
  - "repo:crates/hive-wiki/src/rag.rs#sha256:c0954e64efc99f7856f15995c0b3b2cb8bae005eee8e615034da7c095a68bb7e"
  - "repo:crates/hive-wiki/src/store.rs#sha256:fc43e1bf4d35b7eb1533e1a01c3ba541f5f33d6d996fb70cb9cea7f21b853ac5"
  - "repo:crates/hive-wiki/src/store/freshness.rs#sha256:aaea806d5543632cf6ebf6c9faee349e6d67a97f9b8c8bd753bd0da9e02582b7"
  - "repo:harness/skills/knowledge-capture/references/scan.md#sha256:98c25cae1177c35202944996aa09486e1de2bdadd35eaeb15b0c9fe276ee1117"
  - "repo:harness/skills/knowledge-recall/SKILL.md#sha256:7d4e1aea9f3ea5cdf8a1d098a59eec202e351a29dc1b9f9236f0ed3eff118f78"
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
