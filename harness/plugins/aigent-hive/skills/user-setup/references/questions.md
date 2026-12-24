# One canonical question view

The installed CLI's question catalog owns order, conditions, defaults, validation and translation.
Do not maintain another question list or load the full schema for normal setup. Quick setup does
not authorize resetting existing choices. New blocking and live interruption controls are off.

For an explicitly requested explanation, a pending question ID, or an unknown input key, use:

```text
hive setup --scope user --user-root <home> --describe --question <question-id> --output json
```

The response contains one localized question, its current value and source, within 8KiB. A value
that exceeds the budget is explicitly omitted with its digest; never treat omission as an empty
choice. Use the explicit `--describe --section <section>` view if the user needs that full detail.
Neither describe nor a summary grants mutation, external delivery or monitor consent.
For already supplied custom choices, use only the relevant section to obtain the exact
`question.key`, input type and options. Copy those keys without renaming them; do not guess from labels.

For normal agent-driven completion, ask one pending question at a time in chat from this view and
let the CLI validate the patch. Every interactive setup question lists going back to the previous
question as one of its options, so the user can change an answer before it is saved. Do not reconstruct the full answer document, or change saved
language from the language of an unrelated user message.

The backup folder question (`user-backup-mode`, then `user-backup-location` for a chosen folder)
is asked once per install while no backup answer is saved: at first setup, or in the first setup or
terminal update after updating a setup made before 0.17.0. Ask it in quick and custom setup alike.
Save the answer even when it is the default folder. Never ask it again after an answer is saved.
An update without a terminal never asks: the default folder stays, the result has
`data.backup_question_pending: true`, and the question waits for the next interactive run. Change
the folder only when the user asks: `--section backup`, `--backup-dir <path>|default` or
`hive storage backup move`.

Per-host usage questions repeat once for each selected app, in the stored app order, only when
usage monitor is on. Ask them in this order for one app before the next app: (1) whether the
subscription has a 5-hour limit; (2) only after yes, which limits to check: 5-hour only, weekly
only, or both; without a 5-hour limit, check weekly only and skip this question; (3) one
remaining-percent threshold from 0 to 99 for a single checked limit, or two separate thresholds
for both. Antigravity reports provider quota pools (5-hour and weekly pools such as `gemini-5h`,
`3p-5h`, `gemini-weekly`, `3p-weekly`): ask whether the plan has a 5-hour limit and check the
selected windows just like other hosts (older weekly-only `five_hour_limit: false`, `windows: weekly`
configs remain valid and apply one threshold to every pool). Name the app in each question. The keys are
`/usage_monitor/host_windows/<host>/{five_hour_limit,windows,five_hour_threshold_remaining_percent,weekly_threshold_remaining_percent}`
and the concrete question IDs end with `-<host>`. Never answer for another app or reuse one app's
answer for another.

The preview-browser question (`user-browser`) stores `/browser/target`. Before asking it, read the
operating system's default browser once with one read-only query and patch the raw answer into
`/browser/detected_default`: Windows `reg query HKCU\Software\Microsoft\Windows\Shell\Associations\UrlAssociations\https\UserChoice /v ProgId`;
macOS the `https` handler in `defaults read com.apple.LaunchServices/com.apple.launchservices.secure LSHandlers`;
Linux `xdg-settings get default-web-browser`. If the query fails, leave the key unset. Hive uses
that browser only when it is Chromium based and falls back to Chrome (Antigravity's built-in
browser tool remains governed by user-level browser preferences). Never change browser,
extension or host settings from this step.
