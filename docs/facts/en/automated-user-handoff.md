---
schema_version: 1
pair_id: automated-user-handoff
topic_slug: automated-user-handoff
language: en
counterpart: ../ko/automated-user-handoff.md
title: "Automated Work Before User Handoff"
summary: "Hive finishes safe automatable work before handing concise user-owned steps to the maintainer."
tags: [automation, behavior, handoff]
aliases: ["todo handoff", "user-owned steps"]
sources:
  - "repo:.agents/directives/01-behavior.md#sha256:f0e3e1b8bfdb01097a5ce9d3bb3dd0be7289ab97847e3c7883e758b11183fcd0"
  - "repo:crates/hive-cli/src/user_directives.rs#sha256:f6c718e119b5589f14bf469db0d6ece92e0a58aa6a3395f2659ecff7ff9f0b7d"
  - "repo:crates/hive-cli/src/user_install.rs#fn:render_user_guidance#sha256:e439cd04eb43986f09381999012ab83151b3fdaa0602ce6d9c2d69fd2a23e07a"
  - "repo:harness/skills/usage-guard/references/control.md#sha256:6ebc88c5fb6c652b322cf4dc73f65efd72b32c0763ff613b507f257797f2d708"
  - "repo:harness/template/AGENTS.md.jinja#sha256:fe7f06cc88b566a9ab1ef2919d8ca43830aa963a98208c084c56b5c12f26c864"
links: [language-consistency, source-development]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# Automated Work Before User Handoff

Source agents and installed consumer harnesses finish every safe, authorized,
in-scope automatable action before presenting pending work. The handoff contains
only user-owned steps, each with the exact location or command, expected result
or evidence, and the reason user authority is required. Failures and impossible
actions are separated with their cause and recovery path. Acceptance requires
matching source and consumer projections plus regression tests. Origin: the
maintainer requested actionable guidance instead of a bare pending-task list.

Usage exhaustion also defers handoff writes and cleanup. The existing guard receipt is retained without another tool call. A short halt notice is not a completion claim.
