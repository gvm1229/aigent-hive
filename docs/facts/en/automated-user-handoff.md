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
  - "repo:.agents/directives/01-behavior.md#sha256:6c21a24e2876efcb2f27bda85d0d4d314f51d172caf1a3ebd3788d2433714f46"
  - "repo:crates/hive-cli/src/user_directives.rs#sha256:7105037fe778192405a5476d87e26926bf0a4a4464640a42f862c43e5fb84dd6"
  - "repo:crates/hive-cli/src/user_install.rs#fn:render_user_guidance#sha256:871db8638a4b3851d9b779b8262ea89dc575c64fbc6fd49499f4eac254cd1b37"
  - "repo:harness/skills/usage-guard/references/control.md#sha256:d8762f1d4ea96d7ee0e71eb9eb6922d37d7f28e474f32d8f9a44524966a2a0b1"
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
