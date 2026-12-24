---
schema_version: 1
pair_id: usage-thresholds
topic_slug: usage-thresholds
language: en
counterpart: ../ko/usage-thresholds.md
title: "Usage Monitor Thresholds"
summary: "The user selects the global threshold for notices and new automatic work; a project may only raise it."
tags: [project, setup, usage]
aliases: ["Project usage threshold", "Usage notice threshold"]
sources:
  - "repo:docs/decisions/ADR-0012-global-onboarding-shared-index.md#sha256:dea6123b7b193eb760a37b198566f9318d868fd7035491ac10756de0d4315530"
  - "repo:docs/decisions/ADR-0032-usage-monitor-only.md#sha256:81d48339d0dac0a33f64dccfe576588dbcb909bfed9a1a0deb76d2fb34230f21"
links: [global-onboarding, usage-monitor-targets, usage-sensor-policy]
reviewed_revision: "git:ced55f4d0b18b259c9b43e0f9622b6d617a65737"
status: active
---

# Usage Monitor Thresholds

A threshold is the notice threshold and the floor for new automatic work; it never stops work. The
user selects the global value during setup. A registered project can only choose a higher
remaining-usage threshold, so the effective value is `max(global, project)`. No project profile or
document provides a fixed percentage. Turning the global monitor off turns it off for every project.
Migration keeps the old single threshold as the global value and rejects invalid or unauthenticated
configuration without writes. The Hive source workspace uses the global threshold. Non-Hive folders
do not inherit it and cannot change it through a project-target request.
