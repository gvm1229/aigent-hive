# Cloud environment `aigent-hive` readiness probe

Probed on 2026-11-30 from a Claude Code cloud session on the `main` checkout
(`a5ca75f8`). Only variable names, set/unset state and value lengths are
recorded; no values.

## Environment variables

| Name | State |
| --- | --- |
| `HIVE_DISCORD_BOT_TOKEN` | set (length 72) |
| `HIVE_DISCORD_WEBHOOK_URL` | set (length 121) |
| `GH_TOKEN` | set (harness-provided) |
| `GITHUB_TOKEN` | set (harness-provided) |
| `GH_NO_UPDATE_NOTIFIER` | set |
| `NPM_CONFIG_USERCONFIG` | set |
| `CARGO_HTTP_CAINFO` | set (proxy CA bundle) |
| `RUSTUP_HOME` | set |
| `RUST_BACKTRACE` | set |
| Other `DISCORD*`, `CARGO*`, `RUST*`, `NPM*` | none |

## Tools

| Tool | Version / result |
| --- | --- |
| git | 2.43.0 |
| rustc | 1.97.0 |
| cargo | 1.97.0 |
| rustup active toolchain | `stable-x86_64-unknown-linux-gnu` (from `rust-toolchain.toml`; clippy and rustfmt installed) |
| python3 | 3.13.18 |
| PyYAML (`import yaml`) | 6.0.3 |
| node | 22.23.5 |
| npm | 10.9.9 |
| gh | 2.89.0 (`gh api repos/gvm1229/aigent-hive` works) |
| jq | 1.7 |
| unzip | 6.00 |

## Network (HTTP status through the agent proxy)

| URL | Status | Note |
| --- | --- | --- |
| https://github.com | 400 | Proxy answers 400 on the bare root; `git ls-remote origin` works |
| https://api.github.com | 200 | |
| https://index.crates.io/config.json | 200 | |
| https://static.crates.io | 404 | Root has no page; a `.crate` download returns 200 |
| https://registry.npmjs.org/aigent-hive | 200 | |
| https://pypi.org/simple/pyyaml/ | 200 | |
| https://discord.com/api/v10/gateway | 200 | Discord API reachable |
| https://static.rust-lang.org | 200 | |

## Build and checks

| Step | Result |
| --- | --- |
| `cargo build --locked -p hive-cli` (cold) | succeeded in 73 s |
| `python3 scripts/check-plan-state.py` | succeeded (`status: valid`, version 0.16.1) |

## Conclusion

Nothing blocking was found: the Discord variables are set, every needed
registry and the Discord API are reachable, and the toolchain builds the CLI.
The environment has no setup script requirement for these steps, but a cold
`cargo build` costs about 73 s per fresh container; a setup script that runs
`cargo fetch --locked` (or a first build) would move that cost to container
creation.
