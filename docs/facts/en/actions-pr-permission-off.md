---
schema_version: 1
pair_id: actions-pr-permission-off
topic_slug: actions-pr-permission-off
language: en
counterpart: ../ko/actions-pr-permission-off.md
title: "Actions PR Permission Stays Off"
summary: "The repository setting that lets GitHub Actions create and approve pull requests stays off and is never proposed."
tags: [github-actions, policy, security]
aliases: ["Allow GitHub Actions to create and approve pull requests", "can_approve_pull_request_reviews"]
sources:
  - "repo:.agents/directives/05-security-safety.md#sha256:a516e965e83fa9a53e3d6e2927006b0232ab876d763ef9b11fae256aec231e2b"
  - "repo:docs/decisions/actions-pr-permission-off.md#sha256:3358b66d2ac7b8c51080314d975d30c35c6e74edb5ec9cdaf38d0bec3ee17c5e"
links: [branch-naming-policy]
reviewed_revision: "git:cd1a5d62ec91299d22428de20083a18287f4ce57"
status: active
---

# Actions PR Permission Stays Off

The repository setting "Allow GitHub Actions to create and approve pull requests" stays off, and an agent never enables or proposes it (maintainer, 2026-12-23). One switch covers both creating and approving, so a hijacked job could approve its own pull request. Example: to start the weekly im-not-ai sync early, an agent proposed this setting plus a one-file main exception; the setting was turned off the same day and PR #576 was closed unmerged. When a scheduled job needs a pull request, it pushes a branch and keeps one `sync-pr-needed` issue open; a session opens the pull request.
