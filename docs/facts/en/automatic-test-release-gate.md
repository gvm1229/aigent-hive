---
schema_version: 1
pair_id: automatic-test-release-gate
topic_slug: automatic-test-release-gate
language: en
counterpart: ../ko/automatic-test-release-gate.md
title: "Automatic Numbered-Test Release Gate"
summary: "A completed authorized product milestone publishes and accepts one numbered test automatically; source-only or identical product changes cannot create one."
tags: [automation, product, release]
aliases: ["numbered public test gate"]
sources:
  - "repo:.agents/directives/references/ci-and-candidates.md#sha256:67a094024d58fa2f5be23a8e1f6eb59ccf5c76e509750c5a5ca8fedcaebda09c"
  - "repo:.github/workflows/release.yml#sha256:18c44204dff1dbdc0145097f86393aa56be685ff172c0478f8f074143a515ec6"
  - "repo:docs/public-test-product.json#sha256:5b06c1f6a99ee71b9cd6eda8c04cdfa90ab91b9b222645b2d2305d905b8fe017"
  - "repo:scripts/check-test-release-gate.py#sha256:e731d6d5596df4e18adcade302d11ec2a0735205b25a1689e8461d6ceedb5ae7"
links: [source-development, v0-9-full-release]
reviewed_revision: "git:140913559ab6a428546e25fba7c7efbb775e5eef"
status: active
---

# Automatic Numbered-Test Release Gate

No separate approval prompt for a numbered test. At milestone completion,
the agent writes the next package number, checked plan IDs, and product digest to
`docs/test-release-intent.json`. `check-test-release-gate.py` compares that intent and the accepted
product tree with the candidate. New product bytes proceed through candidate,
publication, and public acceptance automatically. Identical product trees, docs, plans, facts,
source-only Skills/directives, tests, CI, and notices are refused. Stable approval stays explicit.

Required CI must pass for the exact candidate SHA. Record changed retry inputs; investigate
all failed jobs and OS-gated forms after a second same-family failure. No unchanged retry.
