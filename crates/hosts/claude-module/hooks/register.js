// Written by Hive. `hive install` replaces this folder, and everything works without it too.
import { atom, read, update } from 'claude-code'

// `hive install` puts the real paths here.
const PROGRAM = '$PROGRAM'
const FOLDER = '$FOLDER'

// Readable as a border on a light and on a dark page.
const COLORS = {
  Athena: '#4f7fc4',
  Artemis: '#3f9c8f',
  Hephaistos: '#8b62c9',
  Apollon: '#c08a1e',
  Eileithyia: '#c76a9a',
  Poseidon: '#2f8fb8',
  Demeter: '#6a9a3b',
  Aither: '#7d8794',
  Hades: '#c4453f',
  Aphrodite: '#d0658a',
}
const BLOCK = /---\n\*\*Hive · (\w+)\*\*([\s\S]*?)\n---/

const told = atom({ plugin: 'hive-screen', key: 'told' }, null)

// The status line knows the limits only in a terminal. This knows them in the desktop app too.
async function limits($, e, next) {
  const result = await next(e)
  const known = e.changed.includes('rateLimits') ? e.rateLimits.filter(one => one.resetsAt) : []
  if (known.length) {
    const windows = known.map(one => [
      one.kind,
      { used_percentage: one.percentUsed, resets_at: Math.round(Date.parse(one.resetsAt) / 1000) },
    ])
    const stdin = JSON.stringify({ rate_limits: Object.fromEntries(windows) })
    try {
      await $.process.run([PROGRAM, 'status-line', 'claude'], { stdin, timeoutMs: 5000 })
    } catch {
      // Hive was removed or moved. Its check says so, and nothing here depends on it.
    }
  }
  return result
}

// Hive's hooks run beneath this and write down what the user should see.
async function look($, e, next) {
  const result = await next(e)
  try {
    const text = await $.fs.read(`${FOLDER}/local/screen/${e.session_id}.json`)
    const latest = JSON.parse(text)
    await update($, told, old => (old && old.at === latest.at ? old : latest))
  } catch {
    // No file means that there is nothing to show.
    await update($, told, () => null)
  }
  return result
}

async function band($, e, next) {
  const now = await read($, told)
  if (!now || e.props.hasSurvey) return next(e)
  const { Box, Text } = $.ui.resolve(e)
  const boxes = now.notices.map(({ title, text }) =>
    h(
      Box,
      { borderStyle: 'round', borderColor: COLORS[title], paddingX: 1, gap: 1 },
      h(Text, { bold: true, color: COLORS[title] }, `Hive · ${title}`),
      h(Text, null, text),
    ),
  )
  return h(Box, { flexDirection: 'column' }, ...boxes)
}

// A skill ends with such a block, because no hook sees a skill run.
function box($, e, next) {
  const found = BLOCK.exec(e.props.text)
  if (!found || !COLORS[found[1]]) return next(e)
  const { Box, Markdown } = $.ui.resolve(e)
  const [block, title, rest] = found
  const before = e.props.text.slice(0, found.index).trim()
  const after = e.props.text.slice(found.index + block.length).trim()
  return h(
    Box,
    { flexDirection: 'column' },
    before && h(Markdown, { text: before }),
    h(
      Box,
      { borderStyle: 'round', borderColor: COLORS[title], paddingX: 1 },
      h(Markdown, { text: `**Hive · ${title}**${rest}` }),
    ),
    after && h(Markdown, { text: after }),
  )
}

export const register = on => {
  on('session.measure', limits)
  on('classic.SessionStart', look)
  on('classic.UserPromptSubmit', look)
  on('classic.Stop', look)
  on('ui.render', { component: 'AbovePrompt' }, band)
  on('ui.render', { component: 'AssistantMessage' }, box)
}
