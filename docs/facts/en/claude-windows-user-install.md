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
  - "repo:crates/hive-cli/src/usage.rs#sha256:36da1a29825662d425ff1aa7723ee0a11341fb0f52f46a4d9888f59a83602a43"
  - "repo:crates/hive-cli/src/user_install.rs#sha256:582b1e07775f1a34a03002f26d30bf6696bba5508fe4227d9c3ef1edf5c811f3"
  - "repo:crates/hive-cli/src/user_install/host_state.rs#sha256:eed698e01220fb0d3c407ae20b72cf602a4438dee4cd623c4b39264ba2297e65"
  - "repo:scripts/qualify-claude-user-install.py#sha256:29efd013c8f258c979e14095297db8e277737bfdbb63620ec776dd315fe2de52"
  - "repo:tests/results/legacy/af6a478d5074c2d3a277.md#sha256:ff1b2012dc26150493fa439cf4eab9f546d64549640d94622d9e1ee9704ff9bd"
  - "repo:tests/results/runs/20261001T234717-11673280f355.md#sha256:72fa345ddb6e4feff83592041055cf32edb4a3bd3347cee6a5af5423328ea692"
links: [multi-host-user-install, supported-hosts]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# Claude Windows User Installation

Claude marketplace registration rejects Windows verbatim paths even when validation accepts them. Hive keeps canonical filesystem paths internally and converts only Claude command arguments. Files are written before registration; rollback can remove them after failure.

Safe diagnostics retain bounded stderr, exit status, fixed classification and output sizes/digests without raw output. Ambiguous recovery preserves external state and its journal.

The isolated native CLI test covers ordinary, space-containing and Korean paths, install, validation, reinstall, update and foreign data preservation. It does not prove interactive Skill discovery or model-driven questions.

Public `0.11.1-test.6` passed Windows Claude `2.1.163` CLI qualification.
