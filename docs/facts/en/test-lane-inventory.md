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
  - "repo:docs/guides/test-lanes.md#sha256:82f272b1f341403ae069ffee08d0e162831573c4ed775fa9cccb83bcb8777852"
  - "repo:scripts/test-lanes.py#sha256:7ad7ac5ab1c25c61d4b78b36185d84998b9368e16a89e75947ee674ff938a6eb"
  - "repo:scripts/test_artifacts.py#sha256:07b6644f90e9133eb624eb7089a287bd2a1e41faffbb695105ee2c1cfcb857a7"
  - "repo:tests/conformance/contracts/test_run_role_contracts.py#sha256:20e5c7b9c2580d4865f1199b3127416d1a68f85ba0b83c7adccfffd0da5fa944"
  - "repo:tests/conformance/integration/test_connected_setup_lifecycle.py#sha256:8ca44465aa3fbcc6e1d6faa0494fb6241bfc98f224712c441757c6494dc6739f"
  - "repo:tests/conformance/lanes.toml#sha256:de24e500c0f02dc623601a505aa2ff07d7aace724893b63871bcb7ced840a05a"
links: [release-verification, test-fault-isolation]
reviewed_revision: "git:2c804e7809832adcdd9cba8ec1cfd8f4e0bffb6e"
status: active
---

# Test Lane Inventory

Purpose packages replace phases. `tests/conformance/lanes.toml` assigns recursive `test_*.py` to documentation/security/contract/integration/release. Missing/duplicates fail; selects changed lanes; logs JSON timings. Stability/upgrade tests and fixtures stay.

`daily` requires reviewed paths and Git evidence. Unknown/expired records or unique storage >20GiB need attention. Tests default `CARGO_INCREMENTAL=0`; overrides stay. Processes, links and changed files block deletion. Inventory v2 excludes directory size, checks names/types/times/identity/file sizes; old formats need review. Review deps/build/incremental separately to keep frozen files in place. Cleanup creates no tests/ documents or commits; audits use `.agents/work/test-artifacts/cleanup/`.
