# Sensor fallback

Read only after a qualified native-sensor failure.

4. If native sensing is unavailable or unsupported and CodexBar is missing, report the returned provider-specific notification and exact `next_action`. Do not substitute a different provider:

   ```text
   hive usage fallback-install --host codex|claude --dry-run --output json
   ```

   Antigravity has no CodexBar fallback: a CodexBar-style reader would use Antigravity sign-in credentials outside the official runtime, which Google's Antigravity terms forbid. Only Antigravity's own statusLine usage callback (`hive usage capture --host antigravity --stdin-json`, bundled as `bin/hive-antigravity-usage-capture` in the Antigravity plugin) counts. The plugin's root `hooks.json` registers `hive usage monitor hook --host antigravity` on `PreToolUse`.

   Decline executes nothing, preserves core Hive use, and leaves automatic work without a measurement (`hive.usage-unknown-automatic`). Package-manager unavailability remains a sanitized unsupported result.
5. On explicit install acceptance, run the provider-specific dry run first and show its fixed package-manager command. Apply only after fresh current-action confirmation:

   ```text
   hive usage fallback-install --host codex|claude --apply --confirm-install --output json
   ```

   Never infer consent, install silently, request credentials, reinstall a provider CLI, or suggest CodexBar API-key or manual-cookie setup.
