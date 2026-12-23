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
  - "repo:crates/hive-cli/src/discord.rs#sha256:6a7ac0e917ad6ecb4f7cc34f0f6d65fb54170815f9ae0ba9351c7ed985ca1b29"
  - "repo:crates/hive-cli/src/usage_control.rs#fn:halt_notification#sha256:91ff55b9223b6aa88ed66cf817878c5f75c8ae3e333f86bea5f7a919f2f16180"
  - "repo:crates/hive-cli/src/usage_control.rs#fn:parse_installed_config#sha256:417b8d4fa767dd75a196a3105be3183d284ecd633203ad8292aa7d4e10dafb89"
  - "repo:crates/hive-cli/src/usage_control.rs#fn:read_run_notification_context#sha256:b248a79f6a2c57d9a38d66cef2b0a313845e4b8d4412cbf9105a8f49f1f35df8"
  - "repo:crates/hive-cli/src/usage_control.rs#fn:record_discord_notification#sha256:09b69de638c7f3141628113349ab3277b67a9ed4503f10ae843f1f24a7361171"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:migrate_legacy_discord_webhook#sha256:ecc348916704baed6792cc77303728be9e8e54d2a515c3a9a2b5f7350d3b142e"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:progress_contains_secret#sha256:74e0e5610ac1bfdd2b4d3c89951cb19424fcda0bc04df5861d96d00ede386a66"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:validate_discord_channels#sha256:1852b18df199aba3c4085928a838b9b7b7409dcb41bef4e8abbc1f6b83880733"
  - "repo:docs/archive/plans/foundations/v0.10.0-notion-candidate.md#sha256:f863a6c59dde7c117e9b4b294cb0974e051ffca5970d830cfa75e50d9799dc4f"
  - "repo:docs/archive/plans/releases/0.9.0/discord-onboarding-v09.md#sha256:91a27ed57ddd259ac0a3270ee9242243f0a567bdae3fc756b90f76303c01c037"
  - "repo:docs/decisions/ADR-0018-notion-wiki-backend.md#sha256:6603786fd896bbcf38f0310f2ee655ffb19d20b8fbe637b6cd9f6db3f86c273d"
  - "repo:docs/research/discord-notion-host-integrations.md#sha256:5b26108090c75343964f5452c3b7fd20a1df6300feda8561847bad6feb1748b9"
  - "repo:harness/skills/user-setup/SKILL.md#sha256:4ab2027757f52985fc76e55bb49378f6fe1160872a87c76398a4db737f3276f9"
  - "repo:schemas/user-setup.schema.json#sha256:20bf81e1b48f8bc306dd3e9adf726f8cd4f83d1dc4a098e360aad4d9503e0438"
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
