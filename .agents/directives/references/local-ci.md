# Local CI

- Local CI (maintainer, 2026-12-22): when GitHub cancels a job because no hosted runner was
  available, and the current computer has that job's OS and architecture, run that job's `ci.yml`
  steps locally instead of waiting. Use a clean worktree at the exact PR head SHA, the CI run's own
  artifacts as input, and an isolated build folder. A pass counts as that job's success for a merge
  to `develop`. First post a PR comment with the job, SHA, OS, commands, result and limits.
  Never use it for a job that ran and failed, for code from outside contributors, for `main`, or
  for release, candidate or stable evidence; those need green GitHub CI.
- Documentation-only PR (maintainer, 2026-12-23): merge to `develop` as soon as the task is complete;
  do not wait for CI. First pass `dev-check.py quick` and the documentation tests locally. It must
  change only documents; product, Skill, script, test or workflow changes still wait for CI.
