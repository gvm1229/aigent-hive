---
schema_version: 1
pair_id: verified-execution-evidence
topic_slug: verified-execution-evidence
language: en
counterpart: ../ko/verified-execution-evidence.md
title: "Verified execution evidence"
summary: "Activation requires task-bound receipts; a node retry stop is not task completion."
tags: [orchestration, skills]
aliases: []
sources:
  - "repo:.agents/directives/01-behavior.md#sha256:e373145454c116628fad86ece324ce5603415c4c4d0337ea2a24bf686f4cf4fb"
  - "repo:.agents/directives/references/run-closure.md#sha256:38980a987cadcfe6457e446f879111f0116638f01b502feaa16bfff933aa6a2f"
  - "repo:harness/project-bases/0.16.1/skills/verified-workflow/SKILL.md#sha256:f06e29b9f7738d4ef33c16bd45fea4844e9408b87ee287c611d152d2f6c76cf6"
links: [host-neutral-continuation, verified-workflow]
reviewed_revision: "git:55b0498374de1a10818ab15b2b0eda5fbb4a645d"
status: active
---

# Verified execution evidence

The directive repair requires task-bound initialization and validation receipts before claiming
verified activation. A retry stop is not outer-task closure. Inspect closure readiness and current
criteria, not command success. Source work uses source policies; consumer run state cannot live at
the source root. Without a supported isolated run binding, continue under the source plan without
claiming verified execution. Instructions alone do not prove host-level final-response interception.
