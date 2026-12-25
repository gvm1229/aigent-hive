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
  - "repo:.agents/directives/04-documentation-state.md#sha256:798e2138c299eab89cc2b4ad34b64c3873cc46da336ef8404488dd88d146e9b7"
  - "repo:.agents/directives/references/planning-contract.md#sha256:8eb39afed11ed33ae1e72aaa94b1c3daceed53d92defa438e999187af00571ea"
  - "repo:docs/plans/README.md#sha256:92ade385fccf02a8a30cc13030131f65488bc06b1d503195f9c1cf4559817faf"
  - "repo:harness/template/AGENTS.md.jinja#sha256:fe7f06cc88b566a9ab1ef2919d8ca43830aa963a98208c084c56b5c12f26c864"
links: [automated-user-handoff, source-development]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# Plan Persistence

A plan that spans sessions or that the user will review goes to an appropriate canonical
Markdown file unless the current request explicitly opts out and no other durability rule
applies. Shorter work needs only a conversation task list (maintainer, 2026-12-23). This
source repository keeps directive `04`. Session output
must not mirror the saved plan verbatim; it provides a concise summary and path,
or only the path for extensive review. Acceptance requires matching source and
consumer guidance plus projection tests. Origin: durable plans
without long plan text in the session. `PLAN.md` revision is a
monotonic integer change counter: historical `1.99` followed by `2.00` means 99 then
100, not a new plan generation.
