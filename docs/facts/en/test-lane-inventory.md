---
schema_version: 1
pair_id: test-lane-inventory
topic_slug: test-lane-inventory
language: en
counterpart: ../ko/test-lane-inventory.md
title: "Test Lane Inventory"
summary: "Purpose-based test packages preserve every stability regression under one executable lane inventory."
tags: [release, test, verification]
aliases: ["conformance lanes", "test inventory"]
sources:
  - "repo:docs/guides/test-cleanup.md#sha256:ff6a2ce93c809bf773968f020f432235b43e0ee07a0251a78708839fe3332272"
  - "repo:docs/guides/test-lanes.md#sha256:459cd3c705c268e10ad297f662d6644a886cf511b07871b9d468f8b2a2a92f91"
  - "repo:scripts/test-lanes.py#sha256:dbef46f0b112f3b773cce76786ba07ccc4b8ec0bd27f6440774eb6abaf3a34a2"
  - "repo:scripts/test_artifacts.py#sha256:07b6644f90e9133eb624eb7089a287bd2a1e41faffbb695105ee2c1cfcb857a7"
  - "repo:tests/conformance/contracts/test_run_role_contracts.py#sha256:f9eac25428b7ea5843deca04746f91f7c69af871f757e6a7d208457c34998a6f"
  - "repo:tests/conformance/integration/test_connected_setup_lifecycle.py#sha256:8ca44465aa3fbcc6e1d6faa0494fb6241bfc98f224712c441757c6494dc6739f"
  - "repo:tests/conformance/lanes.toml#sha256:b3847cdece50114f72af004e1fdced1523965db1a9d2ec62e76473a05b7c4290"
links: [release-verification, test-fault-isolation]
reviewed_revision: "git:2c804e7809832adcdd9cba8ec1cfd8f4e0bffb6e"
status: active
---

# Test Lane Inventory

Purpose packages replace phases. `tests/conformance/lanes.toml` assigns recursive `test_*.py` to documentation/security/contract/integration/release. Missing/duplicates fail; selects changed lanes; logs JSON timings. `--shard K/N` gives each module to one shard; `--jobs N` runs modules in parallel. CI proves that the shards equal the inventory. Stability/upgrade tests and fixtures stay.

`daily` requires reviewed paths and Git evidence. Unknown/expired records or unique storage >20GiB need attention. Tests default `CARGO_INCREMENTAL=0`; overrides stay. Processes, links and changed files block deletion. Inventory v2 excludes directory size, checks names/types/times/identity/file sizes; old formats need review. Review deps/build/incremental separately to keep frozen files in place. Cleanup creates no tests/ documents or commits; audits use `.agents/work/test-artifacts/cleanup/`.
