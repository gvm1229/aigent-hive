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
  - "repo:docs/guides/test-lanes.md#sha256:626693d07deaaf79bde89db640f6e09f0654f417d99cbaf57823fc9cd162012e"
  - "repo:scripts/test-lanes.py#sha256:8e25bd910be7c4557fab7a170011398407afb40f6944e079923e265bb2753545"
  - "repo:scripts/test_artifacts.py#sha256:07b6644f90e9133eb624eb7089a287bd2a1e41faffbb695105ee2c1cfcb857a7"
  - "repo:tests/conformance/contracts/test_run_role_contracts.py#sha256:76b3ca6dea80f0da390d90e4c0a3e26daac0f4026d1ba56409b6397b002e78cb"
  - "repo:tests/conformance/integration/test_connected_setup_lifecycle.py#sha256:8d12b9bdf2b19806fc6a492b87b89ac1ba956ca20c2fd1ec368752ae5600c823"
  - "repo:tests/conformance/lanes.toml#sha256:0244c606611665738c473f992e9813173a8bb01e33c7c4c724c2b3526308afce"
links: [release-verification, test-fault-isolation]
reviewed_revision: "git:2c804e7809832adcdd9cba8ec1cfd8f4e0bffb6e"
status: active
---

# Test Lane Inventory

Purpose packages replace phases. `tests/conformance/lanes.toml` assigns recursive `test_*.py` to documentation/security/contract/integration/release. Missing/duplicates fail; selects changed lanes; logs JSON timings. Stability/upgrade tests and fixtures stay.

`daily` requires reviewed paths and Git evidence. Unknown/expired records or unique storage >20GiB need attention. Tests default `CARGO_INCREMENTAL=0`; overrides stay. Processes, links and changed files block deletion. Inventory v2 excludes directory size, checks names/types/times/identity/file sizes; old formats need review. Review deps/build/incremental separately to keep frozen files in place. Cleanup creates no tests/ documents or commits; audits use `.agents/work/test-artifacts/cleanup/`.
