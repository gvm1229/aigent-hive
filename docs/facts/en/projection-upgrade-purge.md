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
  - "repo:crates/hive-cli/src/project_upgrade.rs#sha256:431f6c1fcff475bfd3659d6333d3447ebfb0a19a6c69fbd7c11e22a62ddfb58a"
  - "repo:crates/hive-cli/src/user_install.rs#sha256:56e95d22d0b9423964c0df40f9d58b87f599c8763a30d7550ce7141c34ced36c"
  - "repo:crates/hive-cli/src/user_setup.rs#sha256:574870058f477842826af2105bac10863d016b61b2b604bada3f8773256cbf1a"
  - "repo:crates/hive-update/src/merge.rs#sha256:f9c983dc6fb71aa50994332395faaa55058d8e95add818221bed9c8073510558"
  - "repo:harness/skills/project-refresh/SKILL.md#sha256:8c252fa5ef5c4c40647cc11127a404f0bac7c096648e8b3ca9f8af9655203067"
  - "repo:harness/skills/user-setup/SKILL.md#sha256:a1ff37ac4c6e7dcfbe2c536f385b80d4c58b03fb9506a1fe905acbe6f46fa15a"
  - "repo:tests/conformance/contracts/test_static_contracts.py#sha256:00e6895b10e252df016b3f4eeb97479f224d2bb592e283805a9e448b95c23228"
links: [consumer-session-coordination, hive-preserving-uninstall]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# Authenticated Projection Upgrade Purge

Global setup removes retired Skills only when the retired-name ledger and shipped historical digest match. Project refresh uses the authenticated base: delete unmodified retired paths; preserve modified or foreign bytes.

Incoming safety or ownership rules replace overlapping Hive rules in directives and the exact AGENTS marker. Disjoint additions, foreign blocks and other local conflicts retain local priority. Preview, digest approval, atomic apply and rollback remain required.

The cleanup regression fix uses an actual validated removed file as the empty-directory ancestry witness, with no-follow handles. Real project validation and an unchanged second preview check the update; model compliance needs separate evidence.
