# How a version ships

One workflow builds, tests, publishes and installs: `.github/workflows/release-publish.yml`. It ships the same bytes it tested.

## What the names mean

- **Numbered test** (`0.17.0-test.41`, npm tag `test`): good enough to use every day. Install and every check must pass.
- **Stable** (npm tag `latest`): needs the maintainer's approval for that exact version. The workflow takes one only from `main` and only with the maintainer's own words for that version.
- Only the maintainer starts a new major version.

## Steps for a numbered test

1. Raise the version in `Cargo.toml` in a pull request to `develop`, and merge it when green.
2. Run the workflow on `develop` with `publish` off.
3. Run it again with `publish` on and the same version. It publishes, then installs from npm on Linux, Windows and macOS.
4. Install it on a real computer and run `hive install`. Doctor must show no problem.

A published version is never changed or removed. A bad one is followed by the next number. When a run stops halfway, run its failed jobs again. A new run would build other bytes than those already on npm.

## Steps for a stable version

1. The last numbered test was used every day without a serious problem, and every issue of the milestone is closed.
2. Write `docs/notes/VERSION.md`. Update both READMEs to install without `@test`.
3. Raise the version on `develop` and merge when green.
4. The maintainer approves with the words `VERSION 안정판 배포 승인`. Nobody else writes them, and no earlier yes counts. The words alone stop a mistake and not somebody who may start workflows. GitHub stops those only when the environment `release-publication` has the maintainer as required reviewer and allows `main` and `develop` only, which the maintainer sets in the repository's settings.
5. Open a pull request from `develop` to `main` and merge it when green, without squashing.
6. Run the workflow on `main` with `publish` off, then with `publish` on and the approval. It installs from npm on three systems and checks that `latest` points to the new version.
7. Run the workflow "Models" once. Its daily schedule starts when it is on `main`.

## Publishing without a stored password

npm trusts this repository directly, so no token exists that could leak. The trust names the workflow file `release-publish.yml` and the environment `release-publication`, in all six packages: `aigent-hive` and one `@aigent-hive/...` package per platform. Renaming either stops publishing.

npm shows a new version minutes after accepting it, so the platform packages go first and the main package only when all of them are visible.

GitHub Actions must never be allowed to create or approve pull requests here. A hijacked job could then approve its own change.

## Release notes

- Write for someone who knows nothing about the code. Start with what they can now do.
- Say what is missing or unproven. Say what the user must do, if anything.
- Leave out internal names, failures that never shipped, and counts of work done.
