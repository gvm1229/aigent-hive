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
  - "repo:crates/hive-cli/src/project_upgrade.rs#sha256:71707c2f7956c5cfb8aa2255d85694091b28547bc2cadbd6f82b196830ead24e"
  - "repo:crates/hive-cli/src/user_install.rs#sha256:ead9cd18b5b75f1a2427b32bca20067f977a9ef26378441dbc275b23674e4268"
  - "repo:crates/hive-cli/src/user_setup.rs#sha256:ee2871410ddf001c97ccfa236835b7ac72a42359a7d8eaf5dcc281c38426ec80"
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
