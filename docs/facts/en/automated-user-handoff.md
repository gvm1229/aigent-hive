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
  - "repo:.agents/directives/01-behavior.md#sha256:5696381c97edd33d9928fee585ead360cd2584848283871ad4b9f4fa15160680"
  - "repo:crates/hive-cli/src/user_directives.rs#sha256:a97db77c643f5c4ca1256e4eda4f4ac8c3be9d76c83a6c07a0f9ee5b99fea7bc"
  - "repo:crates/hive-cli/src/user_install.rs#fn:render_user_guidance#sha256:7343e75670d7e0db16048b6647750866ad5494c5e3cb384d83dbac0b25ef3a1d"
  - "repo:harness/skills/usage-monitor/references/control.md#sha256:4791a49d08d90087282b134a4f4ca1ba1ba259b0e41d42a470e74eba44f1ac5c"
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

Usage exhaustion also defers handoff writes and cleanup. Existing records stay without another tool call. A short notice is not a completion claim.
