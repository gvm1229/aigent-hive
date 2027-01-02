# Aigent Hive: rules for agents

Hive is a small harness for Claude Code, Codex and Antigravity, written in Rust.
Code is a liability: every feature and every line has to earn its place.

**Key principle: use every host, depend on none.** The user may change hosts at any moment,
and their preferences and workflow must come along with nothing to import. What they would
miss lives in Hive; a host feature is only a way to deliver it. Details: `docs/principles.md`.

## Where things are

- Authority: `docs/plans/active/rewrite-from-scratch.md`. If an instruction conflicts
  with it, ask which wins once, then edit the plan.
- Purpose and limits: `docs/principles.md`. Releases: `docs/release.md`.
- Work items and progress: GitHub issues and milestones. Keep no state, progress or
  decision-log files in the repository.
- Documents made while working on this project stay inside this folder, never in the home
  folder or anywhere else. Those only the maintainer should see, such as guides and reports
  made for them, go to `docs/private/`, which Git ignores. Never commit them.
- Old code: the `legacy` branch, for reference only. Never copy a file from it. Write a
  short behaviour spec, then write the feature from the spec.

## Code

- Build only what is on the plan's keep list (section 6).
- Crates are split by domain. The CLI crate only parses and routes.
- Pass network, clock, process, environment and home directory in. Pass the filesystem
  root as an argument.
- Hosts are data. No `if host == ...` outside the host crate.
- A failing hook fails loudly. Where a host lacks a hook, check at the CLI call and say so.
- Tests live in `tests/` and use the public interface or the real binary. No test reads
  source text, docs wording or plan state.
- No `#[allow]` without a reason and an expiry.
- Do not split a file only to pass the size limit.

## Checks

- Tooling is `cargo xtask`. No Python.
- Run `cargo xtask check` before each push.
- A red `develop` is fixed before anything else.
- Never work around a ruleset or a failing check.

## Git and releases

- Branch from `develop`. Keep pull requests small, each ending in a passing check.
- Never force-push. Never move or delete a tag.
- `main` changes only through the release flow.
- Numbered tests (`test.N`) ship when every check passes. Stable releases need the
  maintainer's approval for that version.
- No attribution lines in commits.

## Writing

- Label claims as measured, inferred or guess. Report failures with their output.
- Questions for the maintainer go to an issue labelled `needs-maintainer`: what is
  decided, why, what each option does, and a recommendation. Keep working on the rest.
