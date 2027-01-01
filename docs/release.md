# How a version ships

One workflow builds, tests, publishes and installs: `.github/workflows/release-publish.yml`. It ships the same bytes it tested.

## What the names mean

- **Numbered test** (`0.17.0-test.41`, npm tag `test`): good enough to use every day. Install and every check must pass.
- **Stable** (npm tag `latest`): needs the maintainer's approval for that exact version. The workflow refuses stable versions until the stable path is built.
- Only the maintainer starts a new major version.

## Steps for a numbered test

1. Raise the version in `Cargo.toml` in a pull request to `develop`, and merge it when green.
2. Run the workflow on `develop` with `publish` off.
3. Run it again with `publish` on and the same version. It publishes, then installs from npm on Linux, Windows and macOS.
4. Install it on a real computer and run `hive install`. Doctor must show no problem.

A published version is never changed or removed. A bad one is followed by the next number.

## Publishing without a stored password

npm trusts this repository directly, so no token exists that could leak. The trust names the workflow file `release-publish.yml` and the environment `release-publication`, in all six packages: `aigent-hive` and one `@aigent-hive/...` package per platform. Renaming either stops publishing.

npm shows a new version minutes after accepting it, so the platform packages go first and the main package only when all of them are visible.

GitHub Actions must never be allowed to create or approve pull requests here. A hijacked job could then approve its own change.

## Release notes

- Write for someone who knows nothing about the code. Start with what they can now do.
- Say what is missing or unproven. Say what the user must do, if anything.
- Leave out internal names, failures that never shipped, and counts of work done.
- State the lines added and deleted against the budget in one line at the end.
