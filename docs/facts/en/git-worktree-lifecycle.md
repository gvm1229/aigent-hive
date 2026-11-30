---
schema_version: 1
pair_id: git-worktree-lifecycle
topic_slug: git-worktree-lifecycle
language: en
counterpart: ../ko/git-worktree-lifecycle.md
title: "Temporary Git Worktree Lifecycle"
summary: "Maintainer sessions may create needed temporary worktrees; owned worktrees and merged branches require verified cleanup."
tags: [git, workflow, worktree]
aliases: ["temporary clone cleanup", "worktree cleanup"]
sources:
  - "repo:.agents/directives/06-session-coordination.md#sha256:0059c98ec73cb412832a714b5170681dda4315c159d1dc466fc822b0897cb034"
  - "repo:.agents/directives/references/git-worktrees.md#sha256:1fc1cc0fbc6c784ef0e6a3bc740b66298b2dabf0374b8e853350c25d4a3e8e6f"
links: [source-development]
reviewed_revision: "git:e032bd9f8a1e404cf473dfd78982c9f7780abb13"
status: active
---

# Temporary Git Worktree Lifecycle

Maintainer sessions may create as many temporary worktrees as parallel or isolated work needs
(maintainer, 2026-11-12). Record ownership and removal boundaries. After work merges or ends,
verify reachability and required pushes, remove owned temporary worktrees, delete merged branches
locally and on origin, then prune. Leave no owned temporary worktree at closure. Preserve dirty
or unmerged work safely; force removal and primary-worktree removal remain prohibited.
