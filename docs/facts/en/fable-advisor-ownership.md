---
schema_version: 1
pair_id: fable-advisor-ownership
topic_slug: fable-advisor-ownership
language: en
counterpart: ../ko/fable-advisor-ownership.md
title: "Fable 검토 소유권"
summary: "Fable 검토 요청의 관리자 원문 인용과 소유자 판단, 제안 기록·계획 연결"
tags: [directives, review]
aliases: []
sources:
  - "repo:.agents/directives/references/agent-delegation.md#sha256:d237895c98316c8fc57a68ed60a8f8ce94de4cda18017b35f1388499a97f4065"
links: [agent-directive-ownership]
reviewed_revision: "git:23107415bcc1287ae88d92fdee2d303e732ef0a6"
status: active
---

# Fable 검토 소유권

Every Fable advisor or plain-Fable pre-stable review brief quotes the maintainer ownership statement
in agent-delegation.md. The read-only advisor owns product purpose and architecture decisions,
and may propose large changes and concrete tasks for delegation. The orchestrator records all
proposals in review evidence and routes accepted ones to the owning plan or a new item. The per-stage review ended with the
overhaul on 2026-12-11; the review now runs by area before the develop-to-main stable merge.
Executors edit; existing safety, plan ownership and version-specific approvals remain in force.
