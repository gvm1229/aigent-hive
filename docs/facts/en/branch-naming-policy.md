---
schema_version: 1
pair_id: branch-naming-policy
topic_slug: branch-naming-policy
language: en
counterpart: ../ko/branch-naming-policy.md
title: "Source Branch Naming Policy"
summary: "Source branches other than main and develop require a work-class prefix; agent-name prefixes are prohibited."
tags: [branch, git, policy]
aliases: []
sources:
  - "repo:docs/guides/branching-rules.md#sha256:66bb4da88933a5fff896f9c12cbf4f3aecbb706e65f838c223ff5c359a96205c"
  - "repo:scripts/branch-policy.py#sha256:91bce0aca720b1630729647a5a8d879edc27dc13f12370a39f0a03f6ff91fb79"
links: [git-worktree-lifecycle]
reviewed_revision: "git:a642bd91e1cabdf80673b836f2e801a2c6cf9b61"
status: active
---

# Source Branch Naming Policy

Only main, develop, or feature/, fix/, release/, docs/, test/, refactor/, build/, and chore/ work branches are allowed. Each task uses its own work branch from develop (2026-12-11); other branches still need explicit creation authority. One source policy checks syntax, creation, rename, commits, push destinations and PR direction, and generates remote restrictions. Local Git hooks and server naming rules enforce supported boundaries. Git 2.45 native rename can bypass reference hooks; use the rename helper, with commit and push checks as additional guards.
