# Verification

## Tiers

1. Work loop: changed Rust crates and related Python tests.
2. Pre-commit: affected crates and nearest behavior/schema/static/regression tests.
3. Pre-push: full Rust/Python suites once per milestone, not per commit.
4. Release: clean-clone CI, all supported OS/architectures, hostile/security tests, install/update
   recovery, signing, provenance and publication qualification.

## Conclusions

- Before you report a capability as impossible, unknown or unsupported, check host tools (deferred
  ones via ToolSearch), CLI `--help`, hook and status-line fields and official docs. Record each
  avenue (place, method, date, result). Without this list the conclusion is invalid; an unchecked
  avenue makes it "unverified". Reason: an unchecked "none" hides real sources.
- A failed step (lookup, check, script, workflow) ends as a failure, never as success: `pipefail`
  for pipes, nonzero exit in scripts, "failed" in reports. Reason: a failure shown as success makes
  the next step trust bad data.
- Every test and check prints `PASS` or `FAIL` with what it checked; silence is a defect to fix
  (maintainer, 2026-12-23). Run Python tests with `-v`. Only a hook Git repeats for every ref may be quiet.
- Fix a faulty or blocked test before anything else depends on it; never bypass or drop it. If it
  cannot be fixed, stop and tell the maintainer.

## Test Artifact Lifecycle

- For local/CI tests producing `tests/work/` or `target/`, use
  `python scripts/test-artifacts.py run --purpose <Korean-summary> --path <owned-path> --command <test-command>`.
- Review/commit `tests/results/runs/*.md` before deletion; a pass is insufficient.
- At closure run `python scripts/test-artifacts.py check`; inspect eligible/expired items and use
  `cleanup --apply --path <exact-path>` after review; remove completed output now.
- Keep live use, failed reproductions and incomplete evidence. Concrete reuse leases: at most
  72 hours. No globs, parent deletion, age-only deletion or automatic deadline renewal.
- Share one build tree. Tests default to `CARGO_INCREMENTAL=0`; an override
  needs bounded reuse. No target per test/retry. Review all consumers before cleanup.
- Hard rule: run `python scripts/test-artifacts.py daily --apply`; remove reviewed output.
  Under 50 GiB free disk, clean before suites; report storage over 20 GiB. Inspect unknown
  ownership; archive small evidence first. See `docs/guides/test-cleanup.md`.
