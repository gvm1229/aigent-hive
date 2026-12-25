---
schema_version: 1
pair_id: project-onboarding
topic_slug: project-onboarding
language: en
counterpart: ../ko/project-onboarding.md
title: "Project Onboarding"
summary: "Project refresh updates facts while preserving a recorded kind choice."
tags: [onboarding, project]
aliases: ["Project setup"]
sources:
  - "repo:crates/hive-render/src/lib.rs#fn:refresh_project_profile#sha256:24d8efb3cbf3899c30c22a47f3983abd7c9969b9a2ffd376414160cbbf76c426"
  - "repo:crates/hive-render/src/lib.rs#fn:resolve_effective_project_preferences#sha256:adfeb5b191d05913f90820044bf242ae0ef2a328093d82a754382db4c9c4caa2"
  - "repo:docs/decisions/ADR-0009-user-plugin-project-knowledge-boundary.md#sha256:68d3ff4ada0f4f64af24a1f11b881c51ae650de438af02c7bf0b84a459c5cc0f"
  - "repo:docs/research/overhaul/OV151-007.md#sha256:a1c37552749a42dc7e48ec0e2ae329af4e3c184a1340f2f5f6a72f240a2b9776"
links: [global-onboarding, shared-index]
reviewed_revision: "git:43a894eb75b9fb5bd6327d47d97ce3665fa7a6e3"
status: active
---

# Project Onboarding

Project setup inherits operational global choices and asks unresolved essentials before the write preview. In 0.15.1 source, refresh preserves explicit, accepted-default, and current-version default project-kind decisions. Only missing decisions or pre-0.15.1 unconfirmed defaults may migrate general to coding. Detection updates project facts and reports a suggestion. Windows source regressions verify this boundary; public three-OS and real host Skill discovery acceptance remain unverified. Earlier 30-case implementation measurements remain in the linked stage evidence. Origin: stage-four review repair.
