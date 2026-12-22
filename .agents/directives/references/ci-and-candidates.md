# Ci And Candidates

## Risk-Tier CI and Candidate Economy

- Match CI to behavior as well as paths. Shipped Skill or directive changes affecting routing,
  consent, execution, or closure require affected behavioral and packaging checks even when all
  files are Markdown. Prose-only work uses documentation integration and starts no
  Rust, cross-platform, native package, runtime qualification, or candidate. Product work runs its
  affected lane, Linux conformance, and the smallest relevant macOS/Windows smoke; full platforms
  remain nightly or candidate evidence.
- CI for a superseded PR or branch commit must cancel when a newer commit for that same PR or ref
  starts. Never apply cancellation to release publication, accepted public tests, or protected
  stable candidate workflows.
- Cache only pinned dependencies per OS; never replace a test, lockfile contract, or artifact.
- Numbered tests follow AGENTS `gate/release-approval`, created once per completed
  user-authorized product milestone. Intermediate commits never publish.
- Before a test candidate, `check-test-release-gate.py` must prove new shipped product bytes against
  `docs/public-test-product.json` and one or more checked non-release implementation plan IDs.
  Missing, stale, identical, source-only, or unplanned evidence refuses the candidate; fix the
  scope or evidence instead of asking the user to approve a release bypass.
- Plans, state, facts, docs, source-only Skills/directives, tests, CI, notices, and identical product
  trees never create or reset a test. Batch product work until milestone verification finishes.
- One always-run protected merge gate verifies risk-matched jobs; never require a conditionally
  skipped product job directly.

- Require green CI for the exact candidate SHA. Check all failed jobs and OS-gated forms.
  Record changed retry inputs; investigate the family after its second failure.
  Diagnose 15-minute stalls; no unchanged retry.
- Local CI (maintainer, 2026-12-22): when GitHub cancels a job because no hosted runner was
  available, and the current computer has that job's OS and architecture, run that job's `ci.yml`
  steps locally instead of waiting. Use a clean worktree at the exact PR head SHA, the CI run's own
  artifacts as input, and an isolated build folder. A pass counts as that job's success for a merge
  to `develop`. First post a PR comment with the job, SHA, OS, commands, result and limits.
  Never use it for a job that ran and failed, for code from outside contributors, for `main`, or
  for release, candidate or stable evidence; those need green GitHub CI.
