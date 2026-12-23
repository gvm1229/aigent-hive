---
schema_version: 1
pair_id: agent-directive-ownership
topic_slug: agent-directive-ownership
language: en
counterpart: ../ko/agent-directive-ownership.md
title: "Agent Directive Ownership"
summary: "Hive routes each rule family to one canonical directive, keeps unspecified development on the active version, and verifies size, route, projection, and duplicate-rule budgets."
tags: [directives, routing, v0-10]
aliases: ["Directive optimization"]
sources:
  - "repo:.agents/directives/01-behavior.md#sha256:f0e3e1b8bfdb01097a5ce9d3bb3dd0be7289ab97847e3c7883e758b11183fcd0"
  - "repo:.agents/directives/04-documentation-state.md#sha256:715c005a7e7a7efe022f5215ba8c8d33b6066bbc2193bdb18ec8a0bb32b98851"
  - "repo:AGENTS.md#sha256:4d8cfd0b9f84517691af196a016ac29c49a5b7b1c703ae0932098e4a017d80d7"
  - "repo:docs/architecture/agent-directive-ownership.md#sha256:c9ba6d31d4274da731672541cee9360104cb1d4e2ffd4d5e4eb09ab54714cab7"
  - "repo:harness/template/AGENTS.md.jinja#sha256:fe7f06cc88b566a9ab1ef2919d8ca43830aa963a98208c084c56b5c12f26c864"
  - "repo:scripts/check-agent-directives.py#sha256:5d43b581164cedd62ae75c0355a54d0a1c57ce3b0a5c23f56c8a8fd6b7b85684"
links: [agent-autonomous-continuation, artifact-boundaries, historical-project-base-coverage]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# Agent Directive Ownership

Source and consumer `AGENTS.md` are small routers. Each detailed rule family has one canonical
owner; generated entrypoints keep approved summaries. The static gate checks byte budgets, routes,
projection parity, the reviewed approval-mention line list and non-allowlisted normalized duplicates. Historical project/user bases stay
immutable. Stable publication needs named-version approval. Without a newly named version, use
the active plan's product version and next numbered public test; never invent a later destination.
Durable maintainer rules for repo agent behavior belong in `.agents/directives/`, or the owning
plan for plan-scoped rules, never only in host-private memory (maintainer, 2026-11-12).
