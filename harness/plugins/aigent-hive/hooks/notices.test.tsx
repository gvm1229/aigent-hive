import { expect, test } from 'claude-code/testing'

import { colorOf, SUB_FUNCTION_COLORS, headerOf, split } from './notices'

const NOTICE = [
  '---',
  '',
  '**Apollon 호출** · 지식 기록 2개',
  '',
  '- [결정] hive/setup: Hive가 없는 프로젝트에는 .hive/를 만들지 않음',
  '- [선호] a\\_b: 전역 Hive만 업데이트',
  '',
  '결과: 새로 기록 2, 같은 내용 있음 0',
  '',
  '---',
].join('\n')

const MESSAGE = { plugin: 'aigent-hive', component: 'AssistantMessage' } as const

test('an exact notice block becomes one notice between the reply text', () => {
  const segments = split(`앞 문단.\n\n${NOTICE}\n\n뒤 문단.`)
  expect(segments.map(segment => segment.kind)).toEqual(['text', 'notice', 'text'])
  const notice = segments[1]
  expect(notice).toEqual({
    kind: 'notice',
    subFunction: 'Apollon',
    called: 'Apollon 호출',
    role: '',
    rest: '지식 기록 2개',
    body: '- [결정] hive/setup: Hive가 없는 프로젝트에는 .hive/를 만들지 않음\n- [선호] a\\_b: 전역 Hive만 업데이트\n\n결과: 새로 기록 2, 같은 내용 있음 0',
    tone: 'plain',
  })
})

test('the one-line notice and the English notice match too', () => {
  const one = split('---\n\n**Apollon called** · no new knowledge to record (3 already present)\n\n---')
  expect(one).toEqual([
    { kind: 'notice', subFunction: 'Apollon', called: 'Apollon called', role: '', rest: 'no new knowledge to record (3 already present)', body: '', tone: 'quiet' },
  ])
})

test('sub-functions keep their own color; Hive notices take the color of their content', () => {
  const apollon = split(NOTICE)[0]
  const hades = split('---\n\n**Hades 호출** · 오래된 파일 삭제 1개\n\n- b.md (건너뜀: in use)\n\n결과: 삭제 0, 건너뜀 1\n\n---')[0]
  const hive = split('---\n\n**Hive 호출** · 파일 변경 1개\n\n- a.md\n\n결과: 변경 1, 건너뜀 0\n\n---')[0]
  const quiet = split('---\n\n**Hive 호출** · 바뀐 파일 없음\n\n---')[0]
  if (apollon?.kind !== 'notice' || hades?.kind !== 'notice' || hive?.kind !== 'notice' || quiet?.kind !== 'notice') throw new Error('no notice')
  expect(colorOf(apollon)).toBe(SUB_FUNCTION_COLORS.Apollon)
  expect(colorOf(hades)).toBe(SUB_FUNCTION_COLORS.Hades)
  expect(colorOf(hive)).toBe('text')
  expect(colorOf(quiet)).toBe('inactive')
  expect(new Set(Object.values(SUB_FUNCTION_COLORS)).size).toBe(Object.keys(SUB_FUNCTION_COLORS).length)
})

test('Hive failures and reasoned skips are red and yellow; plain skips are not', () => {
  const failed = split('---\n\n**Hive 호출** · 파일 변경 2개\n\n- a.md\n- b.md (실패: locked)\n\n결과: 변경 1, 건너뜀 0, 실패 1\n\n---')
  expect(failed[0]).toMatchObject({ tone: 'error' })
  if (failed[0]?.kind === 'notice') expect(colorOf(failed[0])).toBe('error')
  const skipped = split('---\n\n**Hades 호출** · 오래된 파일 삭제 2개\n\n- a.md\n- b.md (건너뜀: in use)\n\n결과: 삭제 1, 건너뜀 1\n\n---')
  expect(skipped[0]).toMatchObject({ tone: 'warning' })
})

test('fenced text, a streaming block, unknown names and plain rules stay text', () => {
  expect(split('```\n' + NOTICE + '\n```').every(segment => segment.kind === 'text')).toBe(true)
  expect(split(NOTICE.slice(0, -4)).every(segment => segment.kind === 'text')).toBe(true)
  expect(split(NOTICE.replace('Apollon', 'Zeus')).every(segment => segment.kind === 'text')).toBe(true)
  expect(split('one\n\n---\n\ntwo').every(segment => segment.kind === 'text')).toBe(true)
})

test('the desktop draws the notice as one bordered box with no separate bar', async $ => {
  const ui = await $.ui.mount({ ...MESSAGE, surface: 'desktop', props: { text: `앞 문단.\n\n${NOTICE}`, isFirstOfReply: true } })
  const bordered = await ui.find({ key: 'hive-notice-1' })
  expect(bordered).toBeDefined()
  expect(await ui.find({ key: 'hive-notice-1-bar' })).toBeUndefined()
  await ui.unmount()
})

test('the terminal and replies without a notice keep the engine drawing', async $ => {
  const terminal = await $.ui.mount({ ...MESSAGE, surface: 'terminal', props: { text: NOTICE, isFirstOfReply: true } })
  expect(await terminal.find({ key: 'hive-notice-0' })).toBeUndefined()
  await terminal.unmount()
  const plain = await $.ui.mount({ ...MESSAGE, surface: 'desktop', props: { text: '그냥 답.', isFirstOfReply: true } })
  expect(await plain.find({ key: 'hive-notice-0' })).toBeUndefined()
  await plain.unmount()
})

test('a sub-function call heads its box as h1 and its summary follows as h2, each on its own line; Hive keeps a bold line', () => {
  const apollon = split(NOTICE)[0]
  const hive = split(['---', '', '**Hive 호출** · 파일 변경 1개', '', '- a.md', '', '결과: 변경 1, 건너뜀 0', '', '---'].join('\n'))[0]
  const quiet = split(['---', '', '**Hades 호출** · 삭제할 파일 없음', '', '---'].join('\n'))[0]
  if (apollon?.kind !== 'notice' || hive?.kind !== 'notice' || quiet?.kind !== 'notice') throw new Error('no notice')
  expect(headerOf(apollon)).toBe(['# Apollon 호출', '', '## 지식 기록 2개'].join('\n'))
  expect(headerOf(quiet)).toBe(['# Hades 호출', '', '## 삭제할 파일 없음'].join('\n'))
  expect(headerOf(hive)).toBe('**Hive 호출** · 파일 변경 1개')
})

test('the heading form Hive now writes for sub-functions becomes one notice with its summary', () => {
  const text = ['앞.', '', '---', '', '# Hades 호출', '', '## 오래된 파일 삭제 1개', '', '- a.md', '', '결과: 삭제 1, 건너뜀 0', '', '---', '', '뒤.'].join('\n')
  expect(split(text)).toEqual([
    { kind: 'text', text: '앞.' },
    { kind: 'notice', subFunction: 'Hades', called: 'Hades 호출', role: '', rest: '오래된 파일 삭제 1개', body: '- a.md\n\n결과: 삭제 1, 건너뜀 0', tone: 'plain' },
    { kind: 'text', text: '뒤.' },
  ])
  expect(split(['---', '', '# Apollon 호출', '', '## 기록할 새 지식 없음', '', '---'].join('\n'))).toEqual([
    { kind: 'notice', subFunction: 'Apollon', called: 'Apollon 호출', role: '', rest: '기록할 새 지식 없음', body: '', tone: 'quiet' },
  ])
  expect(split(['---', '', '# Hive 호출', '', '## x', '', '---'].join('\n')).every(segment => segment.kind === 'text')).toBe(true)
})

test('an empty line separates the summary heading from the list in the box', async $ => {
  const text = ['---', '', '# Hades 호출', '', '## 오래된 파일 삭제 1개', '', '- a.md', '', '결과: 삭제 1, 건너뜀 0', '', '---'].join('\n')
  const ui = await $.ui.mount({ ...MESSAGE, surface: 'desktop', props: { text, isFirstOfReply: true } })
  expect(await ui.find({ key: 'hive-notice-0' })).toBeDefined()
  expect(await ui.find({ key: 'hive-notice-0-gap' })).toBeDefined()
  await ui.unmount()
})

test('the box border is the native bold border, never an Svg image', async $ => {
  const ui = await $.ui.mount({ ...MESSAGE, surface: 'desktop', props: { text: NOTICE, isFirstOfReply: true } })
  expect(await ui.find({ key: 'hive-notice-0' })).toBeDefined()
  expect(await ui.find({ type: 'Svg' })).toBeUndefined()
  await ui.unmount()
})

test('a sub-function notice shows its role as a quote line between the call and the summary', async $ => {
  const role = 'Hive 저장 공간을 측정하고 정리할 파일을 미리 보여 줌'
  const text = ['앞.', '', '---', '', '# Hades 호출', '', `> ${role}`, '', '## 오래된 파일 삭제 1개', '', '- a.md', '', '결과: 삭제 1, 건너뜀 0', '', '---'].join('\n')
  const segments = split(text)
  expect(segments[1]).toEqual({
    kind: 'notice', subFunction: 'Hades', called: 'Hades 호출', role, rest: '오래된 파일 삭제 1개', body: '- a.md\n\n결과: 삭제 1, 건너뜀 0', tone: 'plain',
  })
  if (segments[1]?.kind !== 'notice') throw new Error('no notice')
  expect(headerOf(segments[1])).toBe(['# Hades 호출', '', `> ${role}`, '', '## 오래된 파일 삭제 1개'].join('\n'))
  const one = split(['---', '', '# Apollon called', '', '> Saves, searches and maintains Hive knowledge and moves it to another computer.', '', '## no new knowledge to record', '', '---'].join('\n'))[0]
  expect(one).toMatchObject({ role: 'Saves, searches and maintains Hive knowledge and moves it to another computer.', body: '', tone: 'quiet' })
  const ui = await $.ui.mount({ ...MESSAGE, surface: 'desktop', props: { text, isFirstOfReply: true } })
  expect(await ui.find({ key: 'hive-notice-1' })).toBeDefined()
  await ui.unmount()
})
