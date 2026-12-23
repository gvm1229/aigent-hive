---
schema_version: 1
pair_id: source-knowledge-scan-validation
topic_slug: source-knowledge-scan-validation
language: ko
counterpart: ../en/source-knowledge-scan-validation.md
title: "검토 지식 스캔 검증 정합성"
summary: "candidate·apply 공통 credential 검증과 사람용 review ID 오인 방지"
tags: [knowledge, scan, source, v0-9-4, validation]
aliases: ["검토 source 가져오기", "스캔 검증 정합성"]
sources:
  - "repo:crates/hive-cli/src/knowledge.rs#fn:run_scan#sha256:11d8600e34dff80fc8e5f95e9c42f96dced081c4f0d7298d50e05c196aa369a3"
  - "repo:crates/hive-wiki/src/store.rs#fn:reviewed_claim_provenance_summary#sha256:3b0a4c33c5f94fdb72868819afde62721867a5ada74d930c8d8dc9d5d66d3a06"
  - "repo:crates/hive-wiki/src/store.rs#fn:reviewed_to_claim#sha256:ce168039158f271cf16df0a618ffcc9f59fb8fd1e3692eb8558c2031e4b4daa6"
  - "repo:crates/hive-wiki/src/store.rs#fn:validate_reviewed_claim_basics#sha256:4f7cdaa44221270fb29e4add1d0ea0363c8ee4fb863fc99036ee174fc4e954c4"
  - "repo:crates/hive-wiki/src/store.rs#fn:validate_reviewed_claims_for_apply#sha256:cc69130b4649cc9429122599f7105b6835b3898671f4320fff3fb64fa2220b2a"
links: [knowledge-cross-project-access, knowledge-portability-scan, source-development]
reviewed_revision: "git:2c804e7809832adcdd9cba8ec1cfd8f4e0bffb6e"
status: active
---

# 검토 지식 스캔 검증 정합성

`hive knowledge scan --candidates`와 `--apply`의 검토 claim credential 검증 공통화. registry·index
mutation 전 거부, 오류에는 raw source 대신 reviewed claim ID와 statement field 표시.

canonical scan provenance의 사람용 요약에서 review ID 제거, typed metadata 유지. 일반 설명형 ID의
opaque credential 오인 방지. source claim: project-private 유지, explicit collection 조회 필요.
