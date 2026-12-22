---
schema_version: 1
pair_id: plan-persistence
topic_slug: plan-persistence
language: en
counterpart: ../ko/plan-persistence.md
title: "Plan Persistence"
summary: "Plans that span sessions or need user review go to canonical Markdown; session references stay concise."
tags: [documentation, plan, state]
aliases: ["Markdown plan authority"]
sources:
  - "repo:.agents/directives/04-documentation-state.md#sha256:be105e66c67e0e8c3c0af651e9161bbf587b7fbc58f4834a4cd81f328c24b280"
  - "repo:.agents/directives/references/planning-contract.md#sha256:2feef974c98619edade9f42d3700155479dfee8838dd6a76242726165c69ec58"
  - "repo:docs/plans/README.md#sha256:5af3d677937e72dc528e81a4ad86d050934193781b26847caaf48c74fdacb8ad"
  - "repo:harness/template/AGENTS.md.jinja#sha256:fe7f06cc88b566a9ab1ef2919d8ca43830aa963a98208c084c56b5c12f26c864"
links: [automated-user-handoff, source-development]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# Plan Persistence

A plan that spans sessions or that the user will review goes to an appropriate canonical
Markdown file unless the current request explicitly opts out and no other durability rule
applies. Shorter work needs only a task list in the conversation (maintainer, 2026-12-23;
installed user guidance). In this source repository, directive `04` still decides which plans
are saved. Session output
must not mirror the saved plan verbatim; it provides a concise summary and path,
or only the path for extensive review. Acceptance requires matching source and
consumer guidance plus projection tests. Origin: the maintainer requested durable
plans without duplicating long plan text in the session. `PLAN.md` revision is a
monotonic integer change counter: historical `1.99` followed by `2.00` means 99 then
100, not a new plan generation.
