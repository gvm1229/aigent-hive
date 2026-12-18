---
schema_version: 1
pair_id: projection-upgrade-purge
topic_slug: projection-upgrade-purge
language: en
counterpart: ../ko/projection-upgrade-purge.md
title: "Authenticated Projection Upgrade Purge"
summary: "Hive removes retired Skills and replaces direct safety or ownership conflicts only after authenticating the prior Hive projection."
tags: [consumer-harness, preservation, skills, upgrade]
aliases: ["PUG93"]
sources:
  - "repo:crates/hive-cli/src/project_upgrade.rs#sha256:f28c6086b9beeb00d4bc41598796b0711b16dff8813d431771b99cba9c3a2895"
  - "repo:crates/hive-cli/src/user_install.rs#sha256:3a71cccafff031d4052967e91445658ccce112ae4907787b1ea5c8f2eb54d4d0"
  - "repo:crates/hive-cli/src/user_setup.rs#sha256:b62719b659baa740fa9d10a80ddc17a3b5f7227e52a6b7827991b84eb20f9e73"
  - "repo:crates/hive-update/src/merge.rs#sha256:f9c983dc6fb71aa50994332395faaa55058d8e95add818221bed9c8073510558"
  - "repo:harness/skills/project-refresh/SKILL.md#sha256:e0ba936b3097f564589fdc0b8d587ee83dbbca831115d94d2676dcb0037788a1"
  - "repo:harness/skills/user-setup/SKILL.md#sha256:c5b5782ffcb87d70ff7440cf66807307340743ec210432e708a95d3cd74a8af6"
  - "repo:tests/conformance/contracts/test_static_contracts.py#sha256:e3d603a15f432209384f5b8dd0704f876afb67593d641e01ad899fb663789d95"
links: [consumer-session-coordination, hive-preserving-uninstall]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# Authenticated Projection Upgrade Purge

Global setup removes retired Skills only when the retired-name ledger and shipped historical digest match. Project refresh uses the authenticated base: delete unmodified retired paths; preserve modified or foreign bytes.

Incoming safety or ownership rules replace overlapping Hive rules in directives and the exact AGENTS marker. Disjoint additions, foreign blocks and other local conflicts retain local priority. Preview, digest approval, atomic apply and rollback remain required.

The cleanup regression fix uses an actual validated removed file as the empty-directory ancestry witness, with no-follow handles. Real project validation and an unchanged second preview check the update; model compliance needs separate evidence.
