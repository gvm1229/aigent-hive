---
schema_version: 1
pair_id: human-cli-output
topic_slug: human-cli-output
language: en
counterpart: ../ko/human-cli-output.md
title: "Human CLI Output"
summary: "User-facing commands use readable defaults while explicit machine protocols retain their contracts."
tags: [cli, compatibility, output]
aliases: ["human-readable CLI"]
sources:
  - "repo:.agents/directives/02-architecture.md#sha256:4c0dbdcd2149389edd2da95ca3e91a7bfc2929fb1c37cf7f93f647e606da042e"
  - "repo:crates/hive-cli/src/human_output.rs#sha256:9cf1d8d01d21a6996a16f2f90ec355d0ef9724b43de31a4bd45e90bc09ee336e"
  - "repo:crates/hive-cli/src/main.rs#fn:check_target#sha256:de56a9256f885875ca5e72faa3b23e7e086edcf5328d14d3db3945d8d96ad304"
  - "repo:crates/hive-cli/src/main.rs#fn:dispatch#sha256:9c389fa250a058e656e082ab2505c68d466e4f7b8b45f46dbadacc289bd83003"
  - "repo:crates/hive-cli/src/main.rs#fn:doctor#sha256:dd23be28c4e85f032fd1e3abb450ed6455e785936bf7906e3ff3c6737d4d36ae"
  - "repo:crates/hive-cli/src/main.rs#fn:run_human#sha256:bddcb2bdb5bf00bc133ef136a76fe955969ddbbc8ec60e696a3e00b5f13ddda6"
  - "repo:crates/hive-cli/tests/human_output.rs#sha256:0133a98659f4e0787f2dd6a08f98664fd59d5e7ca275a73b2dce08b2afad7cb1"
links: [inert-summon-contract, usage-threshold-provenance]
reviewed_revision: "git:f9a891655ff47acbdc14aff7f8577a9b28217c7e"
status: active
---

# Human CLI Output

The 0.15.1 source defaults user-facing CLI results to the configured Korean or English. A shared renderer shows the result, changed values, relevant files, recovery and next steps. Explicit --output json keeps supported machine schemas, values and exit codes. Previously unsupported JSON requests remain unsupported, except that 0.15.3 adds JSON results for doctor and check-target, and 0.17.0 for --version. Private worker names, hook, policy hook, usage capture and Discord inbound commands always keep their existing wire protocols. Setup summaries and commands such as usage show no longer require the output option. This describes unreleased source behavior, not an installed or published 0.15.1 release.
