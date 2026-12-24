---
schema_version: 1
pair_id: windows-candidate-check
topic_slug: windows-candidate-check
language: en
counterpart: ../ko/windows-candidate-check.md
title: "Windows Candidate Check in GitHub Actions"
summary: "Numbered test candidates are checked on a GitHub Actions Windows runner in a throwaway user root, not on the maintainer PC."
tags: [ci, release, windows]
aliases: ["windows candidate receipt"]
sources:
  - "repo:.github/workflows/release-publish.yml#sha256:a2502b19abaa4e2065a1fc92ee4fc8ca3d38cb6e17246cd918012fcbafd7d7d4"
  - "repo:.github/workflows/release.yml#sha256:18c44204dff1dbdc0145097f86393aa56be685ff172c0478f8f074143a515ec6"
  - "repo:scripts/check-test-release-gate.py#sha256:71655538ac3e730983ff9cc76bb1f30d904ddac5e22895daedeef29b7ba3cfcd"
  - "repo:scripts/qualify-real-host-clients.py#sha256:95b8e49d6d668a330ab235fe4e83d810b5db5e3315082c92d1af0c5bba19c766"
links: [automatic-test-release-gate, release-verification]
reviewed_revision: "git:4f1ec88842fa290c9e6fa40de3394b6624b06076"
status: active
---

# Windows Candidate Check in GitHub Actions

Since 2026-12-18 the maintainer PC no longer checks numbered test candidates. `Release candidate`
job `windows-candidate-check` (test channel) installs the run's exact Windows npm platform package
into a throwaway user root and runs `qualify-real-host-clients.py` with current Claude Code and
Codex CLIs: fresh install, host validation, update from the newest older npm release. No secret or
sign-in. The receipt binds run ID, commit and Windows artifact digests; test publication refuses
any other. Antigravity and a new Claude session stay unverified with reasons; real-PC work is a
`local-task` issue. An unverified Claude Code refuses the candidate. Runs built before this job need the committed real-PC receipt.
