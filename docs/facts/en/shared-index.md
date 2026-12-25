---
schema_version: 1
pair_id: shared-index
topic_slug: shared-index
language: en
counterpart: ../ko/shared-index.md
title: "User-root Shared Index"
summary: "One user-root SQLite index projects enabled global and project Markdown."
tags: [index, knowledge]
aliases: ["Shared knowledge index"]
sources:
  - "repo:crates/hive-cli/src/knowledge.rs#fn:acquire_shared_operation_lock#sha256:852f903002eadea5dcd0c10f454dea7400353b9a4e7573cb6bfc637887a1e01b"
  - "repo:crates/hive-cli/src/knowledge.rs#fn:finish_shared_mutation#sha256:501232d67d2a1d04fc0910e97ea4ea6e4c0b68ff73b9ea857834f4f6512706e3"
  - "repo:crates/hive-cli/src/knowledge.rs#fn:run_ingest#sha256:071ca05fb4411b19b32520c6bd34003cd5e73df30ec1081e60c1398b5d9d280a"
  - "repo:crates/hive-wiki/src/lib.rs#sha256:e4b2e9534b0941f06022628d08b9adf2abd9bcd009cf81acbe9714bdf09fba32"
  - "repo:crates/hive-wiki/src/store.rs#fn:acquire_shared_operation_lock#sha256:71046b60f6753bb233c2935c10984843a505fe9e8c2abad6d9bf42705760cd23"
  - "repo:crates/hive-wiki/src/store.rs#fn:publish_rebuild_locked#sha256:328b1fa51acdc728434a872bd937e267b78a59cc18bc59bc5b3780ce42f56512"
  - "repo:crates/hive-wiki/src/store.rs#fn:rebuild#sha256:db8a6db53148b22baa91f8122285118975d1d50ce74e2017a6d4dcf595b0017c"
  - "repo:docs/decisions/ADR-0012-global-onboarding-shared-index.md#sha256:dea6123b7b193eb760a37b198566f9318d868fd7035491ac10756de0d4315530"
links: [knowledge-storage, project-onboarding]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# User-root Shared Index

Enabled user and project Markdown feeds one disposable SQLite database under the user
root. Projects do not create independent canonical or derived databases. Shared canonical
mutations hold a user-root operation lock from preparation through canonical writes and the
SQLite rebuild. The separate inner publication lock remains available during that operation.
This prevents another process from observing or replacing the first process's dirty journal.
The concurrent same-page ingest and extraction/integration regression tests are the acceptance
criteria for this serialization path, including Windows CI. Origin: PR #18's Windows Phase 1
conformance jobs exposed the dirty-journal race after the other platform checks passed.
