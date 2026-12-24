---
schema_version: 1
pair_id: host-external-integrations
topic_slug: host-external-integrations
language: en
counterpart: ../ko/host-external-integrations.md
title: "Discord Integration and Cancelled Notion Proposal"
summary: "Discord notifications remain supported; the Notion canonical backend proposal is cancelled."
tags: [discord, integration, notion]
aliases: ["Host integration priority"]
sources:
  - "repo:crates/hive-cli/src/discord.rs#sha256:267a3929f97cdff01ed2aa1b2bd9ec7a9c43b9281e9d8883ae379f5dc6eeef6f"
  - "repo:crates/hive-cli/src/usage_control.rs#fn:notify_held_run#sha256:259b95b34dcc3c50725c454ebeb5b2c4eb5f43a9b599cfd1fd6be05ae332eb46"
  - "repo:crates/hive-cli/src/usage_control.rs#fn:parse_installed_config#sha256:9d53adbeb49f86bf67574b0cb3ef69571b9ed1ef9aa2dd31abc4ab610d295d49"
  - "repo:crates/hive-cli/src/usage_control.rs#fn:read_run_notification_context#sha256:98570ad8899bd713a5e1956b9bbd393f158c298960c5144eaac182866de40667"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:migrate_legacy_discord_webhook#sha256:f460e59ba8356a99cc1bd6a087dc356b603d8b2f4cb667f049b6196579636ef5"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:progress_contains_secret#sha256:74e0e5610ac1bfdd2b4d3c89951cb19424fcda0bc04df5861d96d00ede386a66"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:validate_discord_channels#sha256:8d02d25644ee63b8e3825d88ffe5cc072df3407d035b1463691e90680bf69938"
  - "repo:docs/archive/plans/foundations/v0.10.0-notion-candidate.md#sha256:f863a6c59dde7c117e9b4b294cb0974e051ffca5970d830cfa75e50d9799dc4f"
  - "repo:docs/archive/plans/releases/0.9.0/discord-onboarding-v09.md#sha256:91a27ed57ddd259ac0a3270ee9242243f0a567bdae3fc756b90f76303c01c037"
  - "repo:docs/decisions/ADR-0018-notion-wiki-backend.md#sha256:6603786fd896bbcf38f0310f2ee655ffb19d20b8fbe637b6cd9f6db3f86c273d"
  - "repo:docs/research/discord-notion-host-integrations.md#sha256:5b26108090c75343964f5452c3b7fd20a1df6300feda8561847bad6feb1748b9"
  - "repo:harness/skills/user-setup/SKILL.md#sha256:4ab2027757f52985fc76e55bb49378f6fe1160872a87c76398a4db737f3276f9"
  - "repo:schemas/user-setup.schema.json#sha256:222c25d17bc6e0333e43f72ab7a107b059b8ef0f004516a3a0ed62892e3e994f"
links: [knowledge-storage, orchestration-ownership]
reviewed_revision: "git:2c804e7809832adcdd9cba8ec1cfd8f4e0bffb6e"
status: active
---

# Discord Integration and Cancelled Notion Proposal

Discord test and real usage alerts share a localized Markdown renderer; a test notice precedes
the real content. Sections cover usage, safe task details, and a resume instruction. Real alerts
omit raw prompts, session IDs, private paths, and credentials. One Discord bot, no webhook; the
token is read from the fixed `HIVE_DISCORD_BOT_TOKEN`. Setup stores the alert channel ID and
resumable non-secret answers.

The maintainer cancelled the Notion canonical backend proposal on 2026-10-05. Its old design
remains historical reference, not an upcoming v0.10 feature. This cancellation does not remove
the completed Discord integration or authorize deletion of existing product data.
