---
schema_version: 1
pair_id: host-neutral-continuation
topic_slug: host-neutral-continuation
language: en
counterpart: ../ko/host-neutral-continuation.md
title: "Host-Neutral Continuation Gate"
summary: "Host-owned goals or tasks use a bounded closure gate; a whole block requires coverage of every unpassed criterion."
tags: [hooks, orchestration, v0-10]
aliases: ["Continuation closure gate"]
sources:
  - "repo:crates/hive-cli/src/run.rs#sha256:57bd8e3e296fdc030ae3697c1d565ab59857de8bd80f0538f13e608431e67167"
  - "repo:crates/hive-core/src/run.rs#sha256:4e05150d763308cee74f08b96d03502c9a8daf589f7ea4b3bd5d8ec79bf9f133"
  - "repo:harness/project-bases/0.16.1/skills/verified-workflow/SKILL.md#sha256:f06e29b9f7738d4ef33c16bd45fea4844e9408b87ee287c611d152d2f6c76cf6"
  - "repo:tests/conformance/contracts/test_run_role_contracts.py#sha256:3cc11ba23684e14256005df8a189fa8c4e02653c7678c8d7c45716eecf9a9fd5"
links: [agent-autonomous-continuation, consumer-session-coordination, v0-10-product-scope]
reviewed_revision: "git:cd38b4c24b580a8ef800837a91f88e7a0301111c"
status: active
---

# Host-Neutral Continuation Gate

Hive keeps run and closure decisions in provider-neutral Markdown. Read-only `hive run closure`
reports matching plan and status criteria with a closure digest. A `blocked` or `usage-limited`
checkpoint must list every still-unpassed criterion as `blocked_criteria`; a partial list is
rejected without a write. The host owns task execution. Hooks may provide one bounded nudge and
must not mutate host goals, tasks, run state, or passed criteria. One exception records only: the
automatic handoff `Stop` hook may replace its marked block in `HANDOFF.md` and raise the revision
and time in `STATUS.md`.
