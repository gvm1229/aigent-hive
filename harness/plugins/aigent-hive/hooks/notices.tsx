// Hive sub-function notices as a box in the Claude desktop app (OV170-069).
//
// Hive writes each sub-function notice as a Markdown block set apart by `---` lines (`notice_markdown`
// in its JSON results; `crates/hive-cli/src/notice.rs`). Every host can read that block as
// plain Markdown. On the desktop surface this hooks module finds the exact block in an
// assistant reply and draws it as one box with no fill: its whole border, drawn with the
// surface's own corners so nothing sits square on a rounded box, takes the sub-function's theme color.
// Each sub-function color keeps at least 3.7:1 against both the light and the dark background, so one
// color serves both modes. A notice from Hive itself (no sub-function) takes the color of its content:
// red with a failed item, yellow with an item skipped for a reason, neutral for a change and
// dim neutral when nothing changed. Green stays for checks that passed. The sub-function name is
// always written, so no meaning rests on color alone. Under a sub-function call, a `> ` quote
// line states its role (OV170-070) so a user never has to memorize what each sub-function does.
// Anything that does not match exactly, a reply still streaming its closing `---`, and text
// inside a code fence stay as the engine draws them.
import type { Register } from 'claude-code'

/** Theme color of each sub-function (OV170-069), one hex for light and dark mode. */
export const SUB_FUNCTION_COLORS: Record<string, string> = {
  Athena: '#6877d9',
  Artemis: '#0f9463',
  Hephaistos: '#a25fdd',
  Apollon: '#a37c00',
  Eileithyia: '#c4641c',
  Poseidon: '#158c97',
  Demeter: '#668a13',
  Aither: '#2582d4',
  Hades: '#e44343',
  Aphrodite: '#d445a8',
}
const SUB_FUNCTIONS = ['Hive', ...Object.keys(SUB_FUNCTION_COLORS)]
/** Hive's own notice head, and a sub-function notice head from before OV170-069 settled on headings. */
const HEADER = new RegExp(`^\\*\\*((?:${SUB_FUNCTIONS.join('|')}) (?:호출|called))\\*\\*(?: · (.+))?$`)
/** A sub-function notice head: the call as a level-one heading, its summary as a level-two heading. */
const SUB_FUNCTION_HEADING = new RegExp(`^# ((?:${Object.keys(SUB_FUNCTION_COLORS).join('|')}) (?:호출|called))$`)
const SUMMARY = /^## (.+)$/
/** The sub-function's role, written by Hive from `harness/subfunctions.toml` as one quote line under the call. */
const ROLE = /^> (.+)$/
const FENCE = /^\s{0,3}(```|~~~)/
const RULE = /^\s{0,3}---\s*$/
const MAX_LINES = 40
/**
 * One thick border drawn whole (maintainer choice): its corners are the surface's, so no accent
 * sits square on it. Box offers no width beyond `bold`; never draw the border as an Svg image,
 * which cannot follow the box's content length (maintainer rule).
 */
export const FRAME = 'bold'

export type Tone = 'plain' | 'quiet' | 'warning' | 'error'
export type Segment =
  | { kind: 'text'; text: string }
  | { kind: 'notice'; subFunction: string; called: string; role: string; rest: string; body: string; tone: Tone }

/** The border color of a notice: the sub-function's own, or Hive's by what the notice reports. */
export function colorOf(segment: Extract<Segment, { kind: 'notice' }>): string {
  const own = SUB_FUNCTION_COLORS[segment.subFunction]
  if (own) return own
  if (segment.tone === 'error' || segment.tone === 'warning') return segment.tone
  return segment.tone === 'quiet' ? 'inactive' : 'text'
}

function toneOf(body: string): Tone {
  if (!body) return 'quiet'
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
    const head = RULE.test(line) && lines[index + 1] === '' ? headAt(lines, index + 2) : null
    if (!head) {
      plain.push(line)
      continue
    }
    let end = -1
    for (let probe = head.bodyStart; probe < lines.length && probe <= head.bodyStart + MAX_LINES; probe++) {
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
    const body = lines.slice(head.bodyStart, end).join('\n').trim()
    const { called, role, rest } = head
    segments.push({ kind: 'notice', subFunction: called.split(' ')[0] ?? '', called, role, rest, body, tone: toneOf(body) })
    index = end
  }
  flush()
  return segments
}

/** The notice head starting at `at`, with where its body begins; `null` when none is there. */
function headAt(
  lines: string[],
  at: number,
): { called: string; role: string; rest: string; bodyStart: number } | null {
  const heading = SUB_FUNCTION_HEADING.exec(lines[at] ?? '')
  if (heading) {
    let next = at + 1
    const after = (pattern: RegExp) => (lines[next] === '' ? pattern.exec(lines[next + 1] ?? '') : null)
    const role = after(ROLE)
    if (role) next += 2
    const summary = after(SUMMARY)
    if (summary) next += 2
    return { called: heading[1] ?? '', role: role?.[1] ?? '', rest: summary?.[1] ?? '', bodyStart: next }
  }
  const bold = HEADER.exec(lines[at] ?? '')
  return bold ? { called: bold[1] ?? '', role: '', rest: bold[2] ?? '', bodyStart: at + 1 } : null
}

/**
 * The head of a notice box. A sub-function call stands alone as a level-one heading so it is
 * seen first, its role follows as a quote line (OV170-070), and the summary (the rest of the
 * first line) follows as a level-two heading on its own line, with an empty line before the
 * list (maintainer choice). The quote takes the surface's own quote style, so it follows light
 * and dark mode. Hive's own notices keep one bold line.
 */
export function headerOf(segment: Extract<Segment, { kind: 'notice' }>): string {
  if (SUB_FUNCTION_COLORS[segment.subFunction]) {
    const parts = [`# ${segment.called}`]
    if (segment.role) parts.push(`> ${segment.role}`)
    if (segment.rest) parts.push(`## ${segment.rest}`)
    return parts.join('\n\n')
  }
  return segment.rest ? `**${segment.called}** · ${segment.rest}` : `**${segment.called}**`
}

export const register: Register = on => {
  on('ui.render', { component: 'AssistantMessage' }, async ($, e, next) => {
    if (e.surface !== 'desktop' || e.props.isSummary) return next(e)
    const segments = split(e.props.text)
    if (!segments.some(segment => segment.kind === 'notice')) return next(e)
    const { Box, Markdown } = $.ui.resolve(e)
    return (
      <Box flexDirection="column" gap="sm">
        {segments.map((segment, index) =>
          segment.kind === 'text' ? (
            <Markdown text={segment.text} />
          ) : (
            <Box key={`hive-notice-${index}`} flexDirection="column" borderStyle={FRAME} borderColor={colorOf(segment)} paddingX={1}>
              <Markdown text={headerOf(segment)} />
              {segment.body ? <Box key={`hive-notice-${index}-gap`} height={1} /> : null}
              {segment.body ? <Markdown text={segment.body} /> : null}
            </Box>
          ),
        )}
      </Box>
    )
  })
}
