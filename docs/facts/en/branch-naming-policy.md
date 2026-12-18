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
  - "repo:docs/guides/branching-rules.md#sha256:f830bef02f25a68050644976f9c5fa082bbfcb85fb425343d9e150cc5de15fd8"
  - "repo:scripts/branch-policy.py#sha256:e9ba0528a7ef211e65f8bcd7fd542cd8cb16810237637c40cfd3c4ecff01fdf4"
links: [git-worktree-lifecycle]
reviewed_revision: "git:321cc18a4e8888741eb573010e4f51ab936e530d"
status: active
---

# Source Branch Naming Policy

Only main, develop, or feature/, fix/, release/, docs/, test/, refactor/ and build/ work branches are allowed; chore/ is prohibited project-wide (maintainer, 2026-12-18). Each task uses its own work branch from develop (2026-12-11); other branches still need explicit creation authority. One source policy checks syntax, creation, rename, commits, push destinations and PR direction, and generates remote restrictions. Local Git hooks and server naming rules enforce supported boundaries. Git 2.45 native rename can bypass reference hooks; use the rename helper, with commit and push checks as additional guards. Rewriting an existing ref with its unchanged value (pack-refs, gc) passes; creating or moving a disallowed branch is refused.
