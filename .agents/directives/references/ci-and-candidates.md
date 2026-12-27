# Ci And Candidates

## Risk-Tier CI and Candidate Economy

- Match CI to behavior as well as paths. Shipped Skill or directive changes affecting routing,
  consent, execution, or closure require affected behavioral and packaging checks even when all
  files are Markdown. A PR into `develop` runs only fast checks on GitHub; the worker runs the
  affected tests ([rule](development-workflow.md#sessions)), and the newest `develop` commit gets
  the full run (macOS: `local-ci.md`). Prose-only work starts no native package, runtime
  qualification, or candidate.
- CI for a superseded PR or branch commit must cancel when a newer commit for that PR or ref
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

- Require green CI for the exact candidate SHA before publication, not before a build:
  `release-publish.yml` checks the full run. Check all failed jobs and OS-gated forms.
  Never retry unchanged; investigate the family after its second failure.
  Diagnose 15-minute stalls.
