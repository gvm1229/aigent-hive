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
  - "repo:crates/hive-cli/src/user_directives.rs#sha256:c0a0d65b64f3c4f1b5a68f1cadbfb1ce28ac92eaf6e8271e7ede4f3471f9ffea"
  - "repo:crates/hive-cli/src/user_install.rs#sha256:42def0cd91f3043ddc059b3cb256746a30797ffb22ec0261abcb50a600a29d14"
  - "repo:harness/skills/usage-guard/references/control.md#sha256:70daf89a909e18f2e44ea5bc337b96fe3df1f73219444b81215f9ac6dcf1edc7"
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
