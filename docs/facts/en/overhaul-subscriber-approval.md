---
schema_version: 1
pair_id: overhaul-subscriber-approval
topic_slug: overhaul-subscriber-approval
language: en
counterpart: ../ko/overhaul-subscriber-approval.md
title: "Overhaul subscriber notice approval"
summary: "The overhaul subscriber-notice pre-approval ended; the stable go covers the notice."
tags: [overhaul, release, subscriber]
aliases: [overhaul-subscriber-approval]
sources:
  - "repo:docs/plans/overhaul/README.md#sha256:7dc5b01dff258367d3de4254a8cdfbb72280bab20ed38834d8a903fc1267d66f"
links: [stable-release-discord-subscriber-notification]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# Overhaul subscriber notice approval

The 2026-11-12 pre-approval of all subscriber notices ended with the overhaul on 2026-12-11. No standing pre-approval exists. The notice draft is shown with the stable-go question, and that stable approval covers the notice. Notice and committed SHA-256 file reach main through the reviewed develop-to-main PR; `AIGENT_HIVE_SUBSCRIBER_APPROVAL=main-pr` stays set once in `release-publication`. Release verification remains required.
