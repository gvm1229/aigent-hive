> This branch is the frozen old Hive. It is kept for reference and takes no pull requests. The new code is on `main` and `develop`.

# Aigent Hive

> **Update stuck on an older Hive?** Run `npx -y aigent-hive@latest update --confirm`. It runs the newest Hive directly, replaces the global install and moves your settings and registered projects to the new structure.
> If `hive update` fails or says it is unfinished, follow the [update guide](https://aigent-hive-website.vercel.app/update/) step by step; your settings and knowledge stay in place.

<p align="center">
  <img src="docs/assets/branding/hive-readme-banner-en.png" alt="hive — persistent context for every project" width="100%">
</p>

> A provider-neutral local harness for Codex, Claude Code (unverified), and Gemini Antigravity.

**Hand off the work. The AI sees it through and saves the important questions for the end.**
This way of working arrives with 0.17.0 and is not in stable 0.16.1. The agent still stops for
permission prompts, blocking or approval questions and usage limits. In Claude Code and
Antigravity, you send one prepared `/goal` line at the start. Several behaviours in real apps are
still unconfirmed. See the [trusted workflow guide](./docs/guides/trusted-workflow.md) (Korean).

[![Version](https://img.shields.io/badge/version-0.16.1-4C1)](Cargo.toml)
[![Rust](https://img.shields.io/badge/Rust-stable-000000?logo=rust)](rust-toolchain.toml)
[![License](https://img.shields.io/badge/license-Apache--2.0-green)](LICENSE)

[English](./README.md) · [한국어](./docs/readme/README.ko.md)

<!-- AIGENT-HIVE:PUBLIC-STABLE version=0.16.1 release-date=2026-11-26 -->

Hive gives the AI coding apps you already use one consistent setup, project knowledge, Skill
routing, usage safeguards and safe updates. It never asks for model-provider API keys, never
calls model-provider APIs, and never replaces the app's own model runtime.

Stable `0.16.1` is the current public release. See
[GitHub Releases](https://github.com/gvm1229/aigent-hive/releases) for what changed in each version.

## Install the current stable release

```console
npm install -g aigent-hive@0.16.1
```

The npm installer needs Node.js and npm. The installed `hive` is a native binary and needs neither.
Without npm, use the direct installer for your shell:

```sh
# macOS and Linux
curl --proto '=https' --tlsv1.2 -LsSf https://unpkg.com/aigent-hive@0.16.1/install.sh | sh
```

```powershell
# Windows PowerShell 5.1+
irm https://unpkg.com/aigent-hive@0.16.1/install.ps1 | iex
```

```bat
:: Windows Command Prompt
curl.exe -fLo install-aigent-hive.cmd https://unpkg.com/aigent-hive@0.16.1/install.cmd && install-aigent-hive.cmd
```

Direct installers verify the package's exact-version SHA-256 and do not need npm, Node.js or
PowerShell 7. `hive --version` then prints:

```text
AIgent Hive v0.16.1 (released 2026-11-26)
```

## First setup

1. Run `hive update` in an interactive terminal, choose your AI apps, and answer the setup
   questions. Hive previews its changes before applying them and does not touch any project.
2. Open a project in your AI app and paste this prompt once per project:

   ```text
   Configure the local Aigent Hive harness for this project. Use my existing global Hive preferences, inspect only this project, show the exact write preview, and ask me only about choices that require my approval.
   ```

   If the app is not open in the project, replace "this project" with an absolute project path.
   Cancelling a question is not consent, and this prompt does not authorize an update, an optional
   third-party Skill or provider-credential access.

<details>
<summary>Optional: let your AI app do the whole user-level install</summary>

```text
I want the optional one-prompt Aigent Hive setup. Work only at user scope; do not inspect,
initialize, or change any project, repository, folder, or current working directory.

Install the current stable release 0.16.1. The stable install guidance is
https://github.com/gvm1229/aigent-hive#install-the-current-stable-release.
Detect my operating system and active host (Codex, Claude Code, or Gemini Antigravity), asking
me if either is unclear. Check whether Node.js and npm are available. If they are missing,
give me the official OS-specific Node.js installation command and request any approval the host
requires before installing it. Then install the exact Hive release I selected using the official
method in the linked guidance, verify `hive --version`, then run `hive update` once and select
the active host when prompted.

Then begin interactive global setup in this conversation. For a first setup, ask only whether I
want English or Korean first; continue one question at a time. For existing settings, first ask
whether I want to change one setting or review everything. Do not start project setup afterward:
offer the separate project-setup prompt instead. Never ask for provider API credentials or install
an optional third-party Skill.
```

</details>

## Update

Run `hive update` in an interactive terminal. It checks for a newer version, shows the exact
update and installs only after you accept. Declining, closing input or running non-interactively
without `--confirm` installs nothing. When an AI app updates Hive for you, it runs
`hive update --non-interactive --confirm` after you approve; that command never waits for an answer.
Hive never updates silently, and it first copies your settings and the files it will change to
`~/hive-backups`.

Commands print readable Korean or English. Add `--output json` only when a program reads the result.

## Move global knowledge to another computer

`--user-root` is your home directory, not its `.hive` folder. Bundles hold portable canonical
knowledge only: no search index, runtime state, project-private knowledge, credentials or
absolute paths. On the other computer, confirm the SHA-256 matches the one printed at export,
then run `--dry-run`. Run `--apply` only if the dry run reports no conflict or validation error.

```sh
# macOS and Linux, on this computer: export
hive knowledge export --user-root "$HOME" --scope global --bundle "$HOME/Downloads/hive.hivekb"
shasum -a 256 "$HOME/Downloads/hive.hivekb"
# On the other computer: verify, preview, apply
shasum -a 256 "$HOME/Downloads/hive.hivekb"
hive knowledge import --user-root "$HOME" --bundle "$HOME/Downloads/hive.hivekb" --dry-run
hive knowledge import --user-root "$HOME" --bundle "$HOME/Downloads/hive.hivekb" --apply
```

```powershell
# Windows PowerShell, on this computer: export
hive knowledge export --user-root $env:USERPROFILE --scope global --bundle "$env:USERPROFILE\Downloads\hive.hivekb"
Get-FileHash -Algorithm SHA256 "$env:USERPROFILE\Downloads\hive.hivekb"
# On the other computer: verify, preview, apply
Get-FileHash -Algorithm SHA256 "$env:USERPROFILE\Downloads\hive.hivekb"
hive knowledge import --user-root $env:USERPROFILE --bundle "$env:USERPROFILE\Downloads\hive.hivekb" --dry-run
hive knowledge import --user-root $env:USERPROFILE --bundle "$env:USERPROFILE\Downloads\hive.hivekb" --apply
```

## Usage monitor

Hive measures how much of your plan is used, tells you when a threshold or a reset is reached, and
suggests whether to start large or small work now. It never stops a running session or work you ask
for, even at 0% left. Only new automatic work of Hive's own is held back:

- at the share left that you set (20% by default),
- in the last 5% of the weekly limit, and
- shortly before a reset.

```console
hive usage monitor status
hive usage monitor set --tool claude --limit weekly --threshold 20
```

Automatic worker execution is off, and this release has no way to turn it on. This check reports
usage before new automatic work; it never authorizes the work by itself:

```console
hive usage check --target <project> --session-id <id> --process-id <pid> --output json
```

To be sure that no paid usage is spent, turn off paid usage in the account of each AI app.

## Gemini Antigravity support

Hive works with Gemini Antigravity in a narrower way than with Codex and Claude Code.

- **What works:** Hive installs its Skills and instructions into Antigravity. You then use `agy`
  or the Antigravity app yourself, just like the other apps, and Hive reads the usage numbers that
  Antigravity sends on its own.
- **What Hive never does with Antigravity:** start it or steer it by itself. That means no handing
  it a task as a worker, no using it to review or judge another app's work,
  and no automatic restarts. Codex and Claude Code can do these jobs because their own official
  command-line and hook features allow it.
- **Why:** Google's [Antigravity terms](https://antigravity.google/terms) (read 2026-12-17)
  allow calling the unmodified Antigravity CLI from another tool. They forbid using Antigravity
  sign-in tokens in other software and turning Antigravity into a model proxy, and breaking them
  can suspend your Antigravity access. Hive has not yet tested where the allowed use ends, so it
  refuses these jobs by a fixed rule, not a setting you could switch on by mistake. See
  [Other AI providers](#other-ai-providers-and-calls-hive-does-not-make).
- **Gemini models in other tools:** Google's [Antigravity FAQ](https://antigravity.google/docs/faq/)
  points third-party tools to a Gemini API key from Google AI Studio or the Gemini Platform API
  instead. Hive never asks for or stores model-provider API keys, so it does not offer that route.

## Other AI providers and calls Hive does not make

Some calls between AI apps are technically possible, but Hive leaves them out on purpose: a
provider's terms limit them or do not clearly allow them, and breaking those terms can cost you
your account. The terms below were read on 2026-12-17. Hive does not claim a call breaks the
terms unless the terms say so.

| Call | What the terms say | What Hive does |
| --- | --- | --- |
| `claude -p` (Claude Code's non-interactive mode) on your Claude subscription, started by Hive or by another app | Anthropic's [Consumer Terms](https://www.anthropic.com/legal/consumer-terms) (section 3) forbid access by bots, scripts or other automated means unless you use an API key or Anthropic explicitly allows it. The [Claude Code legal page](https://code.claude.com/docs/en/legal-and-compliance) says subscription sign-in is for ordinary use of Claude Code, that products built on Claude should use API keys, and that Anthropic may enforce this without notice. Neither page clearly allows or forbids this call | Held back until the terms clearly allow it |
| Hive starting `agy` or the Antigravity app as a worker or reviewer | Google's [Antigravity terms](https://antigravity.google/terms) (section 6) allow running the unmodified Antigravity CLI in headless mode, also from another tool. They forbid using Antigravity sign-in tokens in other software, turning Antigravity into a model proxy, and sharing one plan between people. Breaking them can suspend your Antigravity access | Not used: Hive has not yet tested the allowed use, and the maintainer keeps it off until then |
| Reading or reusing an app's sign-in token or credential file | Anthropic's legal page forbids tools that collect, store or pass on Claude sign-in tokens. Antigravity terms section 6(a) forbid using its tokens in other software. OpenAI's [Codex sign-in guide](https://learn.chatgpt.com/docs/auth) says to treat `~/.codex/auth.json` like a password | Never |

From 0.17.0, Hive uses another provider only when three checks pass right before each use: you
chose that provider in `hive setup` (the `user-providers` question), a confirmed bridge goes there
from the app you are in, and that bridge's own status check passes. If any check fails, Hive
continues in a fresh session of the same provider and tells you in one line; it never stops for
this reason. Inside one app, Hive uses only that app's own sessions and subagents.

<!-- provider-bridges:en:start -->
| Direction | Status | Why |
| --- | --- | --- |
| Claude Code → Codex | Used after checks | OpenAI's official plugin [codex-plugin-cc](https://github.com/openai/codex-plugin-cc) runs your local Codex CLI with your own sign-in; status check `/codex:setup` |
| Codex → Claude | Not used (unconfirmed) | No official way found; third-party plugins call `claude -p`, which is held back above |
| Antigravity → Claude | Not used (unconfirmed) | Claude models in Antigravity's model picker are documented but not tested |
| Antigravity → Codex | Not used (unconfirmed) | No way found |
| Claude Code → Antigravity | Never used | Hive never starts Antigravity |
| Codex → Antigravity | Never used | Hive never starts Antigravity |
<!-- provider-bridges:en:end -->

## Supported platforms

macOS (Apple Silicon, Intel), Linux (x86_64, arm64) and Windows x86_64. Public test acceptance
covers macOS Apple Silicon, Linux x86_64 and Windows x86_64; macOS Intel and Linux arm64 are
candidate-qualified only. Real app updates were checked on one Windows 11 PC; Codex runs were not
checked and Claude Code subscription behaviour is unverified. macOS builds use ad-hoc signing, and
Windows builds are unsigned unless SignPath Foundation signing is approved; see the
[code signing policy](./docs/guides/code-signing-policy.md).

## What Hive owns

Hive changes only its own marker blocks and manifest-listed files, keeps knowledge as
Markdown/YAML/TOML text, and treats SQLite indexes as rebuildable. It never owns provider
credentials, model sessions, other tools' guidance, or optional third-party Skills without
your approval.

## Documentation

- [Documentation home](./docs/00-home.md) · [Document index](./docs/01-index.md)
- [Product overview](./docs/overview/product.md) · [Development](./docs/guides/development.md)

Development needs Rust stable and Python 3.13, plus PowerShell 7 on Windows; run `python scripts/dev-check.py pre-push`
before pushing.

## QA Contributors

| Name | GitHub | Tested platform or area |
| --- | --- | --- |
| 안희준 | [No-Jyun](https://github.com/No-Jyun) | Windows x64 installation and configuration verification |

## License

Apache-2.0. See [LICENSE](./LICENSE).
