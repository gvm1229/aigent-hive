// Hive god notices as a box in the Claude desktop app (OV170-069).
//
// Hive writes each god notice as a Markdown block set apart by `---` lines (`notice_markdown`
// in its JSON results; `crates/hive-cli/src/notice.rs`). Every host can read that block as
// plain Markdown. On the desktop surface this hooks module finds the exact block in an
// assistant reply and draws it as a box whose colors follow the person's light or dark theme:
// a straight full-width bar on top, a square neutral border, the god call in bold, and color
// only where it carries meaning (red for a failed item, yellow for one skipped with a reason).
// Anything that does not match exactly, a reply still streaming its closing `---`, and text
// inside a code fence stay as the engine draws them.
import type { Register } from 'claude-code'

const GODS = [
  'Hive',
  'Athena',
  'Artemis',
  'Hephaistos',
  'Apollon',
  'Eileithyia',
  'Poseidon',
  'Demeter',
  'Aither',
  'Hades',
  'Aphrodite',
]
const HEADER = new RegExp(`^\\*\\*((?:${GODS.join('|')}) (?:호출|called))\\*\\*(?: · (.+))?$`)
const FENCE = /^\s{0,3}(```|~~~)/
const RULE = /^\s{0,3}---\s*$/
const MAX_LINES = 40

export type Tone = 'plain' | 'warning' | 'error'
export type Segment =
  | { kind: 'text'; text: string }
  | { kind: 'notice'; called: string; rest: string; body: string; tone: Tone }

function toneOf(body: string): Tone {
  if (/\((?:실패|failed)(?::|\))/.test(body)) return 'error'
  if (/\((?:건너뜀|skipped): /.test(body)) return 'warning'
  return 'plain'
}

/** Splits a reply into plain text and exact Hive notice blocks; no match yields one text. */
export function split(text: string): Segment[] {
  const lines = text.split('\n')
  const segments: Segment[] = []
  let plain: string[] = []
  let fence: string | null = null
  const flush = () => {
    const joined = plain.join('\n').trim()
    if (joined) segments.push({ kind: 'text', text: joined })
    plain = []
  }
  for (let index = 0; index < lines.length; index++) {
    const line = lines[index] ?? ''
    const open = FENCE.exec(line)
    if (fence) {
      if (open && open[1] === fence) fence = null
      plain.push(line)
      continue
    }
    if (open) {
      fence = open[1] ?? null
      plain.push(line)
      continue
    }
    const header = RULE.test(line) && lines[index + 1] === '' ? HEADER.exec(lines[index + 2] ?? '') : null
    if (!header) {
      plain.push(line)
      continue
    }
    let end = -1
    for (let probe = index + 3; probe < lines.length && probe <= index + 3 + MAX_LINES; probe++) {
      const candidate = lines[probe] ?? ''
      if (RULE.test(candidate)) {
        end = probe
        break
      }
      if (FENCE.test(candidate)) break
    }
    if (end < 0 || lines[end - 1] !== '') {
      plain.push(line)
      continue
    }
    flush()
    const body = lines.slice(index + 3, end).join('\n').trim()
    segments.push({ kind: 'notice', called: header[1] ?? '', rest: header[2] ?? '', body, tone: toneOf(body) })
    index = end
  }
  flush()
  return segments
}

export const register: Register = on => {
  on('ui.render', { component: 'AssistantMessage' }, async ($, e, next) => {
    if (e.surface !== 'desktop' || e.props.isSummary) return next(e)
    const segments = split(e.props.text)
    if (!segments.some(segment => segment.kind === 'notice')) return next(e)
    const { Box, Markdown } = $.ui.resolve(e)
    const accent = (tone: Tone) => (tone === 'error' ? 'error' : tone === 'warning' ? 'warning' : 'text')
    return (
      <Box flexDirection="column" gap="sm">
        {segments.map((segment, index) =>
          segment.kind === 'text' ? (
            <Markdown text={segment.text} />
          ) : (
            <Box flexDirection="column">
              <Box key={`hive-notice-${index}-bar`} height={1} backgroundColor={accent(segment.tone)} />
              <Box key={`hive-notice-${index}`} flexDirection="column" borderStyle="single" borderColor="inactive" paddingX={1}>
                <Markdown text={segment.rest ? `**${segment.called}** · ${segment.rest}` : `**${segment.called}**`} />
                {segment.body ? <Markdown text={segment.body} /> : null}
              </Box>
            </Box>
          ),
        )}
      </Box>
    )
  })
}
