---
schema_version: 1
pair_id: simple-explanation-default
topic_slug: simple-explanation-default
language: en
counterpart: ../ko/simple-explanation-default.md
title: "Simple Explanation Default"
summary: "Source agents and installed user guidance explain replies at a five-year-old comprehension level and write documents for their own readers while preserving technical names, accuracy, and limits."
tags: [communication, guidance, projection]
aliases: ["concrete examples", "plain-language explanation"]
sources:
  - "repo:.agents/directives/01-behavior.md#sha256:f0e3e1b8bfdb01097a5ce9d3bb3dd0be7289ab97847e3c7883e758b11183fcd0"
  - "repo:.agents/directives/08-human-documentation-style.md#sha256:cfee212ba41b174265bb51443a9234999442e20a759d76d67576e8b658435ffa"
  - "repo:crates/hive-cli/src/user_install.rs#fn:render_user_guidance#sha256:7343e75670d7e0db16048b6647750866ad5494c5e3cb384d83dbac0b25ef3a1d"
  - "repo:docs/guidance-schema.md#sha256:64697678879a32d2803d11f5a3f85213edc79fbd8c07863803abcc660e484721"
  - "repo:harness/template/AGENTS.md.jinja#sha256:fe7f06cc88b566a9ab1ef2919d8ca43830aa963a98208c084c56b5c12f26c864"
links: [language-consistency, verification-result-clarity]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# Simple Explanation Default

Start with user-visible files, settings or knowledge, and the safe next action.
Source agents and installed user guidance apply this to replies and explanations to the user.
Documents and product text are written for their own readers instead (maintainer, 2026-12-23).
Replies use
familiar words, short sentences, one idea at a time, purpose then how and why. Define core terms
such as `digest` on first use. Use helpful examples, analogies, steps, or comparisons without baby
talk or forced length. Preserve numbers, commands, conditions, uncertainty, and evidence limits.
Check comprehension before sending or saving. Source `01-behavior` owns the reply policy; `08` owns
documents. Lists keep one entry per line and separate independently selectable options.
