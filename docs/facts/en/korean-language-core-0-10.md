---
schema_version: 1
pair_id: korean-language-core-0-10
topic_slug: korean-language-core-0-10
language: en
counterpart: ../ko/korean-language-core-0-10.md
title: "Korean Language Core for 0.10.0"
summary: "The Korean language core uses a pinned im-not-ai-derived rule pack, deterministic preservation gates, host-owned local rewrites, humanize-kor, and approved pack rollback."
tags: [korean, language, skill, v0-10]
aliases: ["Korean output gate", "humanize-kor"]
sources:
  - "repo:.github/workflows/public-test-acceptance.yml#sha256:83d1c1e3f50b5e3c6344c91eb2fdbe979e5bcb611d1050d621ea852b0aeb933c"
  - "repo:crates/hive-core/src/korean.rs#sha256:bb575d5e73f1567755656c7e6be98cca871416a052e83e920d95b91e77186188"
  - "repo:docs/architecture/korean-language-core.md#sha256:20e44390a0f608f24c2403c3af42ca4077310f94381048713a78a0ac24805a55"
  - "repo:docs/archive/plans/korean-language-core-0.10.0.md#sha256:d84549268a83748e23da88c1e9c1d51163776e9511b258feb2b79c3318239e09"
  - "repo:harness/language-packs/im-not-ai/2.3.2/manifest.json#sha256:50e8bec5fb4c7a479f9e0800f262d49c3e01258ba3c7b9066aab65ba3f7ca34e"
  - "repo:harness/skills/humanize-kor/SKILL.md#sha256:9b3bab28585b5682de4c5b47f26603bd3c51ae6ab3b4915f615ec4663cbfc162"
  - "repo:scripts/qualify-korean-public-test.py#sha256:86b01fb9eaa23a3362b564f9e98616a2ab76495974f732287d325e15eacb0398"
links: [language-consistency, public-skill-identity, v0-10-product-scope]
reviewed_revision: "git:1b691561aa96be60b3ca6c3af7ebe0997f42226f"
status: active
---

# Korean Language Core for 0.10.0

Five profiles and humanize-kor share the validated active pack selected by the consumer target.
Strict rule parsing, protected spans, change limits and negative-clause checks reject invalid
rewrites; complete semantic equivalence still requires host review. The host owns rewriting,
with at most one automatic retry and exact-source fallback. Pinned im-not-ai 2.3.2 supports
consented staged activation and hash-verified rollback, including recovery from current-pack
corruption. Public Windows/macOS/Linux receipts cover the recorded corpus, not all future text.
