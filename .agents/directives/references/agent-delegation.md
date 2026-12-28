# Agent delegation

Repository agent rules (maintainer, 2026-11-12). Items marked **maintainer PC** apply only there; other environments skip them.

## Roles and launch

- **Codex use resumed (maintainer, 2026-12-11):** the maintainer subscribed again; the [development workflow](development-workflow.md#codex) owns the model rule.
- **Antigravity / Gemini model rule:** human-interactive Antigravity sessions take role models from the [model table](../../../harness/roles/model-tiers.toml) ([model rule](development-workflow.md#antigravity--gemini)). Antigravity/Gemini stays human-interactive only and is never launched as an automated Hive worker. Reason: automated launch risks the provider's terms.
- **Codex scope (maintainer, 2026-12-28):** both orchestrators (Windows and Mac) give every trivial task to Codex, to save Claude usage. Claude sessions do only the tasks that are complicated or need thinking; every other task is trivial. Trivial: running given checks and reporting, collecting facts from logs or runs, mechanical edits with given wording, renames, list and link updates. Never trivial: design, unclear defects, security or data-safety code, review verdicts, merges, releases, installs, anything that needs an approval. A Claude session reviews every Codex result before it is used. The model and effort come from `hive roster models --host codex`, never from a name in the brief. Compatibility checks of Hive with Codex stay with Codex. If Codex is unavailable or low on quota, a light Claude worker does the task and the report says so. This replaces the 2026-11-21 rule that kept Codex to compatibility checks.
- **Codex briefs:** say that nobody answers, that it must not ask, and that session-start routines are skipped. Reason: on 2026-12-28 a `codex exec` run stopped at a question before running two read-only commands. Its `workspace-write` sandbox cannot write `.agents/`: Claude makes those edits; never lift the sandbox for them.
- **Maintainer PC:** launch Codex through `python C:/Users/hojin/.claude/scripts/codex-run.py --brief <file> --workdir <dir> --log <log> --report <report>`; it follows the [Codex model rule](development-workflow.md#codex). It never sets a fast or priority tier. The watchdog runs `codex exec -m <model> --dangerously-bypass-approvals-and-sandbox`. The default sandbox cannot read its own PID for 07 or write `.agents/work/active-sessions/`.
- Outside the maintainer PC launcher, use the Codex config default model; on 2026-11-19 Codex rejected `gpt-6.1-sol` for ChatGPT sign-in ("not supported when using Codex with a ChatGPT account"). Fast mode (`service_tier = "priority"`) is allowed. Codex ULTRAFAST is prohibited: high token use and no support in the maintainer's GPT plan. Never use Claude fast mode.
- Official `codex exec` is allowed; subscription-account `claude -p` headless print mode is prohibited. For checks, running interactive `claude` in a real terminal window (PowerShell on Windows, Ghostty on macOS) is allowed; driving Claude through a pretend terminal stays prohibited (maintainer, 2026-12-28). Codex must use the maintainer's subscribed ChatGPT sign-in; never inspect credential files to check it.
- For 07 preflight, `--user-root` is the HOME directory, e.g. `C:/Users/hojin` on the **maintainer PC**, never `~/.hive`; use the exact worker PID/session and target worktree.
- Write briefs with quoted heredocs (PowerShell: literal here-strings); Windows backslash paths break string literals. Workers fix failures caused by their edits, including stale hashes, links and indexes; stop only the work dependent on out-of-scope failures, subject to 01/07 stops.
- Commit messages follow [Git commits](git-commits.md), including its AI trailer prohibition.
- Every brief cites the [token budget](token-budget.md): open the PR, report once, stop; no CI
  monitors or resumed long transcripts.

## Stalls

- Never terminate a long-running test, build or CI watch mid-way; a non-long command may be killed only after 45 minutes without output.
- If Codex itself has no running command and is quiet for 15 minutes, terminate it and use `codex exec resume <session-id>`; at most two resumes, only for the same task ([one session, one task](../../skills/orchestrator/references/worker-sessions.md)).
- Exception: if a CI step exceeds three times its normal duration, cancel that run, use `gh run rerun <id> --failed`, and record the duration, cancellation and retry in the owning evidence.

## Review and release

- Each PR gets a light orchestrator review. Right before the develop-to-main merge for stable, check usage under 07, then run a Fable review split by area, one reviewer per area ([development workflow](development-workflow.md#review)). Use a **Fable 5.2 advisor** subagent; if none exists in that session, use Fable 5.2 as a plain subagent at its default effort, without an effort override, and record the fallback in review evidence. The per-stage Fable review before each develop merge ended with the overhaul (2026-12-11).
- Every advisor or plain-Fable pre-stable review brief must quote the maintainer (2026-11-12):
  > "This code base is yours. What it's for and how it's built are your call, and you'll keep building on it. If you think that editing something big would contribute to the goal, then you are free to point that out and delegate tasks."
- Review as codebase owner beyond diffs: product purpose and architecture are the advisor's call. It may propose large edits/restructuring toward the goal and concrete tasks for the orchestrator to delegate (to a worker session). The orchestrator records proposals in review evidence and routes accepted ones to the owning plan or a new stage item; never silently drop them. Advisor stays read-only; workers edit. AGENTS always-on boundaries, 05 safety, no provider API calls, plan ownership and version-specific stable/publication approvals remain unchanged.
- Product order: fix -> tests -> notes -> orchestrator PR review -> develop merge -> numbered test from develop (public-test workflows require develop) -> pre-stable Fable review -> stable via develop-to-main PR -> **maintainer PC** update. Existing [release qualification](release-qualification.md) and version-specific approval boundaries still apply.
- For npm dist-tag lag, re-dispatch `release-publish.yml` with the same inputs plus `recover_published_packages=true`; recovery grants no new publication authority.
- Overhaul-scoped approval and stage-review rules ended on 2026-12-11; the [development workflow](development-workflow.md) replaces them. Do not revive those approvals from [the overhaul plan](../../../docs/plans/overhaul/README.md#브랜치-규칙).
