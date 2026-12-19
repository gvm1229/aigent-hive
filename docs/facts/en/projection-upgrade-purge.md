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
  - "repo:crates/hive-cli/src/project_upgrade.rs#sha256:e6afea2c40d202742beb48bffab72f2dfff03cfa74f3528365c83580f4eee773"
  - "repo:crates/hive-cli/src/user_install.rs#fn:historical_user_files_complete#sha256:4bf8d0dbab645c9ae06087753a9de9c810ea71c5b6c0201b507437d6c5ff9c8d"
  - "repo:crates/hive-cli/src/user_install.rs#fn:retired_skill_artifact_paths#sha256:f518bba7593e3e4fe6740661b98c960f1e712e996d49d46aba1a9d48c086de8a"
  - "repo:crates/hive-cli/src/user_setup.rs#sha256:1a13606d1b0ab08479b762022c66a206a0e17d04a817f5b18b6801454e8e7b5e"
  - "repo:crates/hive-update/src/merge.rs#sha256:f9c983dc6fb71aa50994332395faaa55058d8e95add818221bed9c8073510558"
  - "repo:harness/skills/project-refresh/SKILL.md#sha256:e0ba936b3097f564589fdc0b8d587ee83dbbca831115d94d2676dcb0037788a1"
  - "repo:harness/skills/user-setup/SKILL.md#sha256:c5b5782ffcb87d70ff7440cf66807307340743ec210432e708a95d3cd74a8af6"
  - "repo:tests/conformance/contracts/test_static_contracts.py#sha256:ffe09df5505fb2d145fc435ed2905ec7ea7ffccdd245c6a78af8128e353bd468"
links: [consumer-session-coordination, hive-preserving-uninstall]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# Authenticated Projection Upgrade Purge

Global setup removes retired Skills only when the retired-name ledger and shipped historical digest match. Project refresh uses the authenticated base: delete unmodified retired paths; preserve modified or foreign bytes.

Incoming safety or ownership rules replace overlapping Hive rules in directives and the exact AGENTS marker. Disjoint additions, foreign blocks and other local conflicts retain local priority. Preview, digest approval, atomic apply and rollback remain required.

The cleanup regression fix uses an actual validated removed file as the empty-directory ancestry witness, with no-follow handles. Real project validation and an unchanged second preview check the update; model compliance needs separate evidence.
