---
schema_version: 1
pair_id: source-knowledge-scan-validation
topic_slug: source-knowledge-scan-validation
language: en
counterpart: ../ko/source-knowledge-scan-validation.md
title: "Reviewed Scan Validation Parity"
summary: "Candidate and apply share credential validation, and scan provenance excludes human review IDs from its rendered summary."
tags: [knowledge, scan, source, v0-9-4, validation]
aliases: ["Reviewed source import", "Scan validation parity"]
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

# Reviewed Scan Validation Parity

`hive knowledge scan --candidates` and `--apply` now run the same reviewed-claim credential
validation before registry or index mutation. A rejected claim identifies its reviewed claim ID and
statement field instead of incorrectly blaming raw source material.

Canonical scan provenance keeps the review ID in typed metadata and omits it from the human summary.
This prevents an ordinary descriptive ID from being treated as an opaque credential during canonical
claim verification. Source claims remain project-private; explicit collection retrieval is required.
