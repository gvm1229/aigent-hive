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
  - "repo:docs/guides/branching-rules.md#sha256:ea062649672332b52367917c94b1355b8ab8402c8e2fcd5feb22fd4de9b1ef93"
  - "repo:scripts/branch-policy.py#sha256:aaa4a88a48d8fd6ef84c1317acb9cfad6278604dbbff9b62ef67468183a3f556"
links: [git-worktree-lifecycle]
reviewed_revision: "git:321cc18a4e8888741eb573010e4f51ab936e530d"
status: active
---

# Source Branch Naming Policy

Only main, develop, or feature/, fix/, release/, docs/, test/, refactor/ and build/ work branches are allowed; chore/ is prohibited project-wide (maintainer, 2026-12-18). Each task uses its own work branch from develop (2026-12-11); other branches still need explicit creation authority. One source policy checks syntax, creation, rename, commits, push destinations and PR direction, and generates remote restrictions. Local Git hooks and server naming rules enforce supported boundaries. Git 2.45 native rename can bypass reference hooks; use the rename helper, with commit and push checks as additional guards. Rewriting an existing ref with its unchanged value (pack-refs, gc) passes; creating or moving a disallowed branch is refused.
