// Plan usage for Hive, measured by Claude Code itself (OV170-245).
//
// Claude Code gives a mod the plan limits the last response reported: how much of the 5-hour and
// weekly limit is used, and when each resets. It does so in the terminal and in the desktop app's
// Code tab, where no status line runs. This module hands those numbers to the local `hive` command
// that already receives them from the status line, so no user has to connect anything and no agent
// copies a number. It reads no sign-in token, makes no network request and sends no conversation text.
// Without a reading nothing is sent: an absent limit is never reported as 0% used. A failure here
// never holds up Claude's own work.
import type { EngineInterface, Register, SessionRateLimit } from 'claude-code'

const LIMITS = ['five_hour', 'seven_day', 'spend_limit'] as const
/** A shell call may ask Hive for a worker slot, and Hive trusts a reading for 120 seconds. */
export const REFRESH_MS = 30_000
const TIMEOUT_MS = 5_000
const RECEIVE = ['hive', 'usage', 'statusline', '--host', 'claude'] as const

export type Reading = { used_percentage: number; resets_at: number }

/** The limits in the status line's own shape; `null` when no limit has a usable reading. */
export function rateLimits(limits: readonly SessionRateLimit[]): Record<string, Reading> | null {
  const found: Record<string, Reading> = {}
  for (const limit of limits) {
    if (!LIMITS.some(kind => kind === limit.kind)) continue
    const resetsAt = Math.floor(Date.parse(limit.resetsAt ?? '') / 1000)
    if (!Number.isFinite(resetsAt) || !Number.isFinite(limit.percentUsed)) continue
    found[limit.kind] = { used_percentage: limit.percentUsed, resets_at: resetsAt }
  }
  return Object.keys(found).length > 0 ? found : null
}

/** Runs the receiving command. On Windows an npm install is a `.cmd` file, which only `cmd.exe` starts. */
async function deliver($: EngineInterface, limits: readonly SessionRateLimit[]): Promise<boolean> {
  const measured = rateLimits(limits)
  if (!measured) return false
  const stdin = JSON.stringify({
    session_id: await $.session.id(),
    version: (await $.session.version()).version,
    // The desktop app may start a session in the main checkout and run it in a worktree.
    workspace: { project_dir: await $.session.root(), current_dir: await $.session.cwd() },
    rate_limits: measured,
  })
  try {
    await $.process.run(RECEIVE, { stdin, timeoutMs: TIMEOUT_MS })
  } catch {
    await $.process.run(['cmd.exe', '/d', '/c', ...RECEIVE], { stdin, timeoutMs: TIMEOUT_MS })
  }
  return true
}

/** When the last reading went out, in `$.clock.now()` milliseconds; a reload starts over. */
let sentAt = Number.NEGATIVE_INFINITY

/** Sends a reading. Usage is a help, never a gate: a missing or failing `hive` changes nothing for Claude. */
async function send($: EngineInterface, limits: readonly SessionRateLimit[], now: number): Promise<void> {
  try {
    if (await deliver($, limits)) sentAt = now
  } catch {
    sentAt = now
  }
}

export const register: Register = on => {
  sentAt = Number.NEGATIVE_INFINITY

  on('session.measure', async ($, e, next) => {
    await send($, e.rateLimits, await $.clock.now())
    return next(e)
  })

  // A long turn may raise no measurement for minutes, so refresh right before a shell command.
  on('tool.call', { tool: ['Bash', 'PowerShell'] }, async ($, e, next) => {
    const now = await $.clock.now()
    if (now - sentAt >= REFRESH_MS) await send($, (await $.session.usage()).rateLimits, now)
    return next(e)
  })
}
