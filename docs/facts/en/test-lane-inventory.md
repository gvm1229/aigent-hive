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
  - "repo:docs/guides/test-lanes.md#sha256:7d1cf93a46e04a90eb1942478ceaf75657ccfad3d7f1b5187590281ed38e2c7d"
  - "repo:scripts/test-lanes.py#sha256:2509e725fa33c767162001511d61dc265be83cf368ea41c5998b13967fe30487"
  - "repo:scripts/test_artifacts.py#sha256:eb95805e2b70fb5e31c57bbaac9e9df351bc36c8fca93591f2eb404c6b40fd5f"
  - "repo:tests/conformance/contracts/test_run_role_contracts.py#sha256:0cf2f7768f224894d89eae752c7f8306c96768ec3aa1248d671752b35128c311"
  - "repo:tests/conformance/integration/test_connected_setup_lifecycle.py#sha256:fe34441657e6542b4c515261c9b87e1985e62043cefd7ee47abd698b97587f59"
  - "repo:tests/conformance/lanes.toml#sha256:221d053bfdb282e957c35c8c940d7fdeab842577930eddc80d5417417b1f13be"
links: [release-verification, test-fault-isolation]
reviewed_revision: "git:2c804e7809832adcdd9cba8ec1cfd8f4e0bffb6e"
status: active
---

# Test Lane Inventory

Purpose packages replace phases. `tests/conformance/lanes.toml` assigns recursive `test_*.py` to documentation/security/contract/integration/release. Missing/duplicates fail; selects changed lanes; logs JSON timings. Stability/upgrade tests and fixtures stay.

`daily` requires reviewed paths and Git evidence. Unknown/expired records or unique storage >20GiB need attention. Tests default `CARGO_INCREMENTAL=0`; overrides stay. Processes, links and changed files block deletion. Inventory v2 excludes directory size, checks names/types/times/identity/file sizes; old formats need review. Review deps/build/incremental separately to keep frozen files in place. Cleanup creates no tests/ documents or commits; audits use `.agents/work/test-artifacts/cleanup/`.
