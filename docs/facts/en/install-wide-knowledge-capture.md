---
schema_version: 1
pair_id: install-wide-knowledge-capture
topic_slug: install-wide-knowledge-capture
language: en
counterpart: ../ko/install-wide-knowledge-capture.md
title: "Install-wide knowledge capture"
summary: "Hive user-level capture and recall apply in every selected-host project immediately after installation, without project setup."
tags: [capture, knowledge, retrieval, user-root]
aliases: ["Setup-independent knowledge", "Unregistered project recall"]
sources:
  - "repo:crates/hive-cli/src/knowledge.rs#fn:derive_retrieval_collection_authority#sha256:6429823e8be69ad6a0be9ca09723e49b1d65d993a0951829d979652620a3a3ba"
  - "repo:crates/hive-cli/src/knowledge.rs#fn:shared_lint_target#sha256:075f1cbf892729d90b186c7f8de8d34c0f31aa7a970a3c87cd027d38b9337769"
  - "repo:crates/hive-cli/src/knowledge/remember.rs#sha256:be10251ba22af74526b0ca11b0772ca0b1065bbb47ae9bba8439c68a39e96f65"
  - "repo:crates/hive-cli/src/knowledge/retrieve.rs#sha256:640c1095dca088e5ab717f17406085429d9125cdf6e4815d457e914256d4a354"
  - "repo:crates/hive-cli/src/user_directives.rs#sha256:ca34027891f2b3f096de7bda0cc3805a1053c4d96aba0fd1a4eaf6a3dd764cb9"
  - "repo:crates/hive-cli/src/user_install.rs#fn:render_user_guidance#sha256:0f2adc00511fa3c627be605ac3b162f44047abf08a8ee3224e6964fc1e0dc196"
  - "repo:docs/archive/plans/releases/0.9.0/v0.9.0-knowledge-autocapture-regression.md#sha256:351e0b7ff27ece68055db4fcaf792105c34ca713ecdfcbd943d36e05f601608f"
  - "repo:harness/skills/knowledge-capture/SKILL.md#sha256:f66e462d4b2566c4ee325892132c4757346a19d98b3500e2c7dfce60ecd1e59f"
  - "repo:harness/skills/knowledge-recall/SKILL.md#sha256:70d92748489ef7af15631411fa265e8c6ac35e9f90c7c6db5e1e6704f2c826a5"
  - "repo:harness/skills/usage-monitor/references/control.md#sha256:62bc0ec70783977c9dcc1d2182499b1196e458def1f2cd5248bb6f6f5b6f6112"
links: [global-knowledge-rag, knowledge-storage, shared-index]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# Install-wide knowledge capture

Global Wiki guidance reviews turns in every selected-host folder. Project setup, a harness, marker or attached collection is unnecessary for safe user-root capture. Unregistered retrieval excludes private and confidential knowledge. Capture is foreground, agent-reviewed, normalized and bounded; no raw-prompt recorder. Observed exhaustion defers capture and lint without another tool call until a new request receives fresh allowed usage. The archived 0.9.1 Windows evidence covers automatic capture and fresh-session recall.
