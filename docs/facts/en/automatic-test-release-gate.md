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
  - "repo:.agents/directives/references/ci-and-candidates.md#sha256:27b83ce668bd49eeda04dcf0bc179ee516126ad1111b21948e45577bbb5fb9d7"
  - "repo:.github/workflows/release.yml#sha256:2ca38d9eac4b31b8d8f58ecac5db27700d7eb78f3d87c1375f4a45f9c07ac156"
  - "repo:docs/public-test-product.json#sha256:5b06c1f6a99ee71b9cd6eda8c04cdfa90ab91b9b222645b2d2305d905b8fe017"
  - "repo:scripts/check-test-release-gate.py#sha256:71655538ac3e730983ff9cc76bb1f30d904ddac5e22895daedeef29b7ba3cfcd"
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
