---
schema_version: 1
pair_id: implementation-plan-handoff
topic_slug: implementation-plan-handoff
language: en
counterpart: ../ko/implementation-plan-handoff.md
title: "Implementation Plan Handoff"
summary: "The planner resolves material design choices before another model implements the saved steps."
tags: [directives, planning]
aliases: []
sources:
  - "repo:.agents/directives/references/planning-contract.md#sha256:923e09b9f3f4b23761bbe6427b8be82d69e46b05eba6605fb3a644de928458d2"
links: [agent-directive-ownership, plan-persistence]
reviewed_revision: "git:453bda5786f55a11c6e2c03a88bcb13bce5171ac"
status: active
---

# Implementation Plan Handoff

A Hive source plan must be usable by a different implementer without the planner's conversation or reasoning capacity. It specifies paths/symbols, selected design, ordered changes, data/error/compatibility rules, verification and recovery. Material design discrepancies return to the plan owner before dependent edits; independent planned work continues. Implementers read the owning step, not all planning references. This is a source-development rule, not a change to installed consumer guidance.
