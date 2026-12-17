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
  - "repo:crates/hive-cli/src/project_upgrade.rs#sha256:88675ebef8dfd1f6d6cb26f0875aceb842b5cd3c33c45a6eea6cf1ace6d3ee05"
  - "repo:crates/hive-cli/src/user_install.rs#sha256:a5aa68504f3295c251a8d8f4661224a3653e13cc81636d172d18b001b0614021"
  - "repo:crates/hive-cli/src/user_setup.rs#sha256:9ccb50275b50cd4c5bddc62f5eb1846ace868271faa57bea1df301221a3822ee"
  - "repo:crates/hive-update/src/merge.rs#sha256:f9c983dc6fb71aa50994332395faaa55058d8e95add818221bed9c8073510558"
  - "repo:harness/skills/project-refresh/SKILL.md#sha256:8c252fa5ef5c4c40647cc11127a404f0bac7c096648e8b3ca9f8af9655203067"
  - "repo:harness/skills/user-setup/SKILL.md#sha256:fdd79e19294cd0edb044159250e5dc841113aa1f1f74523fcdc0b3e3212d3cb9"
  - "repo:tests/conformance/contracts/test_static_contracts.py#sha256:85bdc964038bbc2c313ab5fa64904789822071f06ff629c0dc9b4938cc6344ea"
links: [consumer-session-coordination, hive-preserving-uninstall]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# Authenticated Projection Upgrade Purge

Global setup removes retired Skills only when the retired-name ledger and shipped historical digest match. Project refresh uses the authenticated base: delete unmodified retired paths; preserve modified or foreign bytes.

Incoming safety or ownership rules replace overlapping Hive rules in directives and the exact AGENTS marker. Disjoint additions, foreign blocks and other local conflicts retain local priority. Preview, digest approval, atomic apply and rollback remain required.

The cleanup regression fix uses an actual validated removed file as the empty-directory ancestry witness, with no-follow handles. Real project validation and an unchanged second preview check the update; model compliance needs separate evidence.
