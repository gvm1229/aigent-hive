---
schema_version: 1
pair_id: plan-persistence
topic_slug: plan-persistence
language: en
counterpart: ../ko/plan-persistence.md
title: "Plan Persistence"
summary: "Plans default to canonical Markdown and session references stay concise."
tags: [documentation, plan, state]
aliases: ["Markdown plan authority"]
sources:
  - "repo:.agents/directives/04-documentation-state.md#sha256:be105e66c67e0e8c3c0af651e9161bbf587b7fbc58f4834a4cd81f328c24b280"
  - "repo:.agents/directives/references/planning-contract.md#sha256:2feef974c98619edade9f42d3700155479dfee8838dd6a76242726165c69ec58"
  - "repo:docs/plans/README.md#sha256:faa14a21fac6e38287d5858a9ffd666fc862f2d91a326b87db05880a3c34f846"
  - "repo:harness/template/AGENTS.md.jinja#sha256:fe7f06cc88b566a9ab1ef2919d8ca43830aa963a98208c084c56b5c12f26c864"
links: [automated-user-handoff, source-development]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# Plan Persistence

Every plan defaults to an appropriate canonical Markdown file unless the current
request explicitly opts out and no other durability rule applies. Session output
must not mirror the saved plan verbatim; it provides a concise summary and path,
or only the path for extensive review. Acceptance requires matching source and
consumer guidance plus projection tests. Origin: the maintainer requested durable
plans without duplicating long plan text in the session. `PLAN.md` revision is a
monotonic integer change counter: historical `1.99` followed by `2.00` means 99 then
100, not a new plan generation.
