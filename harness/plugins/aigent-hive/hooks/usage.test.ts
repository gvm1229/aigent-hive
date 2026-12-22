import { expect, mock, test } from 'claude-code/testing'
import type { On } from 'claude-code'

import { rateLimits, REFRESH_MS } from './usage'

const FIVE = { kind: 'five_hour', percentUsed: 8, resetsAt: '2026-12-22T06:10:00.000Z' }
const WEEK = { kind: 'seven_day', percentUsed: 23.5, resetsAt: '2026-12-27T06:00:00.000Z' }
const MEASURED = { five_hour: { used_percentage: 8, resets_at: 1797919800 }, seven_day: { used_percentage: 23.5, resets_at: 1798351200 } }

type Run = { argv: readonly string[]; stdin: unknown }

/** Answers what the module asks the session, and keeps each command it runs. */
function session(on: On, limits: unknown[], refuse: (argv: readonly string[]) => boolean = () => false): Run[] {
  const runs: Run[] = []
  on('session.id', () => ({ value: 'session-1' }))
  on('session.root', () => ({ value: '/work/project' }))
  on('session.cwd', () => ({ value: '/work/worktree' }))
  on('session.version', () => ({ value: { version: '2.1.354' } }))
  on('session.usage', () => ({ value: { context: { window: 200000 }, rateLimits: limits } }) as never)
  on('session.measure', (_, e) => ({ changed: [...e.changed] }))
  on('process.run', (_, e) => {
    runs.push({ argv: e.argv, stdin: JSON.parse(e.init?.stdin ?? 'null') })
    if (refuse(e.argv)) throw new Error('not found')
    return { value: { exitCode: 0, stdout: '', stderr: '' } } as never
  })
  on('tool.call', () => ({ result: 'ran' }) as never)
  return runs
}

const measure = (limits: unknown[]) => ({ context: { window: 200000 }, rateLimits: limits, changed: ['rateLimits'] }) as never

test('limits take the status line shape; an unusable one is left out, never reported as 0', () => {
  expect(rateLimits([FIVE, WEEK])).toEqual(MEASURED)
  expect(rateLimits([])).toBeNull()
  expect(rateLimits([{ kind: 'five_hour', percentUsed: 8 }, { ...WEEK, kind: 'other' }])).toBeNull()
  expect(rateLimits([{ ...FIVE, resetsAt: 'soon' }, WEEK])).toEqual({ seven_day: MEASURED.seven_day })
})

test('a measurement goes to the local hive command with the session and its folder only', async ($, on) => {
  mock.clock(on, { now: 1_000_000 })
  const runs = session(on, [])
  await $.session.measure(measure([FIVE, WEEK]))
  expect(runs).toEqual([
    {
      argv: ['hive', 'usage', 'statusline', '--host', 'claude'],
      stdin: { session_id: 'session-1', version: '2.1.354', workspace: { project_dir: '/work/project', current_dir: '/work/worktree' }, rate_limits: MEASURED },
    },
  ])
})

test('no reading sends nothing', async ($, on) => {
  mock.clock(on, { now: 1_000_000 })
  const runs = session(on, [])
  await $.session.measure(measure([]))
  await $.tool.call({ tool: 'Bash', args: { command: 'true' } } as never)
  expect(runs).toHaveLength(0)
})

test('a shell command refreshes a reading older than the interval, once', async ($, on) => {
  const clock = mock.clock(on, { now: 1_000_000 })
  const runs = session(on, [FIVE])
  const shell = () => $.tool.call({ tool: 'Bash', args: { command: 'true' } } as never)
  await shell()
  await shell()
  expect(runs).toHaveLength(1)
  await clock.advance(REFRESH_MS)
  await shell()
  expect(runs).toHaveLength(2)
})

test('Windows reaches an npm install through cmd.exe, and a missing hive never stops Claude', async ($, on) => {
  mock.clock(on, { now: 1_000_000 })
  const runs = session(on, [FIVE], () => true)
  await $.session.measure(measure([FIVE]))
  expect(runs.map(run => run.argv[0])).toEqual(['hive', 'cmd.exe'])
  const answer = await $.tool.call({ tool: 'Bash', args: { command: 'true' } } as never)
  expect(answer).toMatchObject({ result: 'ran' })
})
