---
schema_version: 1
pair_id: claude-windows-user-install
topic_slug: claude-windows-user-install
language: en
counterpart: ../ko/claude-windows-user-install.md
title: "Claude Windows User Installation"
summary: "Hive passes ordinary Windows paths to Claude plugin commands and retains bounded safe failure diagnostics."
tags: [claude, installation, windows]
aliases: []
sources:
  - "repo:crates/hive-cli/src/usage.rs#fn:read_bounded#sha256:421e80433534122ca6897c864611bbbe0177723264be246577277f9ae572202f"
  - "repo:crates/hive-cli/src/usage.rs#fn:receive_output#sha256:f3de02e0abfaa155ce8cf85d540362b3981cbc9128d00ea869dda5baf2de618e"
  - "repo:crates/hive-cli/src/usage.rs#fn:spawn_bounded_reader#sha256:2c24ec9a951a6a53845bad20bbf954bd5f32473081898f02ffb83a37e06ae273"
  - "repo:crates/hive-cli/src/user_install.rs#fn:activation_commands#sha256:868b282e12fd1799df972a57545750585467680ee4a3866559a462e9b8948432"
  - "repo:crates/hive-cli/src/user_install/host_state.rs#sha256:12949771a16ce0459df61090024627844baf6466eb75855e9ab280a3a86c497e"
  - "repo:scripts/qualify-claude-user-install.py#sha256:5a1107f92231392d75016fb0e345d64da16b6f27615b70e45142bf012d29eeb3"
  - "repo:tests/results/legacy/af6a478d5074c2d3a277.md#sha256:ff1b2012dc26150493fa439cf4eab9f546d64549640d94622d9e1ee9704ff9bd"
  - "repo:tests/results/runs/20261001T234717-11673280f355.md#sha256:72fa345ddb6e4feff83592041055cf32edb4a3bd3347cee6a5af5423328ea692"
links: [multi-host-user-install, supported-hosts]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# Claude Windows User Installation

Claude marketplace registration rejects Windows verbatim paths even when validation accepts them. Hive keeps canonical filesystem paths internally and converts only Claude command arguments. Files are written before registration; rollback can remove them after failure.

Safe diagnostics retain bounded stderr, exit status, fixed classification and output sizes/digests without raw output. Ambiguous recovery preserves external state and its journal.

A refresh runs `plugin uninstall` then `plugin install`, never `plugin update`: Claude Code skips an update whose version string is unchanged and reuses a cache folder already named after the new version. The plugin version is the build's package version (`0.17.0-test.N` for a numbered test, `0.17.0` for stable). A failed update's rollback registers the earlier version again after the file restore.

The isolated native CLI test covers ordinary, space-containing and Korean paths, install, validation, reinstall, update and foreign data preservation. It does not prove interactive Skill discovery or model-driven questions.

Public `0.11.1-test.6` passed Windows Claude `2.1.163` CLI qualification.
