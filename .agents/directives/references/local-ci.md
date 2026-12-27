# Local Checks By Computer

- Every task that needs a real computer is `local-windows` or `local-mac`, never plain "local"
  (maintainer, 2026-12-23). Track each as one GitHub issue with that label, exact steps and what it
  blocks; a task that needs both computers is two issues.
- Never add an Apple silicon job to everyday CI: GitHub is short of those runners and jobs waited
  for hours. The full run has one macOS job on Intel runners (`macos` in `ci.yml`, OV170-342): lint,
  contracts and unit tests. Merges to `develop` need the fast checks and never wait for a Mac.
- Nothing starts work on the maintainer's Mac: no self-hosted runner, schedule or trigger. The
  maintainer opens a Claude session there; that request approves the listed `local-mac` checks.
  Changing the Mac's real settings or installing there still follows [05](../05-security-safety.md).
- Mac session: in a clean worktree at the latest `develop`, run `python3 scripts/mac-local-checks.py`
  once; it covers every change up to that commit, and only it proves Apple silicon. Post its result table on the open `local-mac`
  check issue, then do the other `local-mac` issues. On a failure find the change that caused it and
  open its fix; keep the check open.
- A macOS cell of the update matrix that GitHub never started for lack of a runner may run in a
  disposable Tart virtual machine on that Mac (maintainer, 2026-12-28), only through
  `scripts/update-matrix/local_vm.py` and in the same maintainer-opened session. The guard, the
  comparison before first use and the joined verdict:
  [update matrix](../../../docs/architecture/update-matrix.md#11-로컬-macos-가상-머신ov170-442).
- Checks that alter an installation refuse a personal computer. `macos-hosted-checks.yml` runs them
  on GitHub before a stable release; no merge waits for it.
- GitHub builds the Apple silicon package on an Intel Mac, which cannot run it. For each candidate
  also run `python3 scripts/mac-local-checks.py --candidate-run <run id>` at its commit.
- Stable is blocked until both Mac checks passed on the candidate's exact product bytes, the hosted
  macOS checks passed, and no `local-mac` issue marked as blocking stable is open. A numbered test
  may go out earlier; its notes then say macOS is unverified.
- Never replace a check that ran and failed, and never run code from outside contributors locally.
- Documentation-only PR (maintainer, 2026-12-23): merge to `develop` with the next batch
  ([rule](development-workflow.md#sessions)) without waiting for its own CI. First pass `dev-check.py quick` and the documentation tests locally. It must
  change only documents; product, Skill, script, test or workflow changes still wait for CI.
