---
schema_version: 1
pair_id: shared-index-target-safety
topic_slug: shared-index-target-safety
language: en
counterpart: ../ko/shared-index-target-safety.md
title: "Shared Index Target Path Safety"
summary: "Shared knowledge commands reject linked consumer targets before canonicalization and ignore the retired project-local stale marker."
tags: [index, security, symlink]
aliases: ["legacy stale marker", "shared knowledge target guard"]
sources:
  - "repo:crates/hive-cli/src/knowledge.rs#fn:read_only_target_is_source#sha256:871c2e4e94712f9fc773f8ef45983e035082f6fc51f76f6654c9711561a9ab54"
  - "repo:crates/hive-cli/src/knowledge.rs#fn:remove_legacy_project_indexes#sha256:80a88e40d5aa85079c969723dab56ceab0095538dadad9deb966cb5dc390a0f6"
  - "repo:crates/hive-cli/src/knowledge.rs#fn:shared_mutation_target#sha256:598e082ba81bc1bf44be44765ec588d43158536816074f00e5720807315e83d9"
links: [knowledge-storage, shared-index]
reviewed_revision: "git:2c804e7809832adcdd9cba8ec1cfd8f4e0bffb6e"
status: active
---

# Shared Index Target Path Safety

Shared knowledge queries and mutations inspect the supplied consumer target and
reject any existing symbolic-link component before canonicalizing the path. The
retired project-local `.hive/index/.stale` marker is inert: shared queries and
rebuilds neither follow nor mutate it. Acceptance: linked registered-project
aliases fail without project changes, while a linked legacy marker remains
unchanged during successful shared-index operations. Origin: cross-platform CI
exposed Windows link tests that a non-elevated local Windows host could not run.
