# OV170-267 `wrap-up` 마지막의 PC 종료 안내: 설계

- 쉬운 요약: 세션 마무리 답변의 맨 끝, 새 세션용 프롬프트 바로 다음에 "지금 PC를 꺼도 되는지"를 눈에 띄는 색 줄로 표시
- 진입: 유지관리자 2026-12-24. "as a final step, after the prompt has been provided to the user, the last bit must be to inform the user whether or not they can turn off their PC then"
- 상태: 구현 완료, 실제 세션 확인 남음([구현 기록](OV170-267.md)). 계획 항목은 [활성 계획](../../plans/active/0.17.0-skills-browser.md)
- 앞선 작업: [OV170-253](OV170-253.md), [OV170-261](OV170-261.md)

## 지금 상태와 근거

- 확인 기준: `develop` `a414ce26f`(2026-12-24)
- `wrap-up` 7절은 "이 세션을 닫아도 되는지"만 판정. PC 종료 안내 없음. 8절은 프롬프트를 답변의 마지막 항목으로 고정
- 저장소의 지침·Skill·Hive 지식 검색 결과, PC 종료 안내 규칙 없음
- 본보기: "0.17.0 release status and update strategy" 세션의 2026-12-18·12-19 답변
  - 빨간 줄은 유지관리자 요청(2026-12-18): "when it's safe for me to turn off my computer, tell me so with appropriate red decorations so that I may spot that easily. Just text is difficult to recognize."
  - 꺼도 될 때 빨간 줄, 아직 안 될 때 노란색 🟡
  - 색 줄 다음 내용: 확인한 것, PC 없이도 계속되는 일, PC를 다시 켜야 시작되는 일과 기한

## 결정

| 항목 | 결정 | 이유 |
| --- | --- | --- |
| 위치 | 새 9절. 프롬프트 다음, 답변의 맨 끝 | 유지관리자 요청 |
| 제공 조건 | 모든 마무리. 사용량 소진으로 도구를 못 쓰는 때만 제외 | 확인 없는 "꺼도 됨" 방지 |
| 7절과의 관계 | 별도 판정으로 유지 | 7절은 이 세션, 9절은 PC 전체. 다른 세션이 일하는 중이면 세션 닫기는 안전, PC 종료는 위험 |
| 답의 종류 | 꺼도 됨 🔴, 아직 안 됨 🟡, 먼저 확인 🟡 | 다른 세션을 볼 수 없는 앱에서 추측한 "꺼도 됨" 방지 |
| 예약 실행 | PC 종료를 막는 이유에서 제외, 끈 동안 놓치는 시각과 기한은 표시 | 본보기 세션의 동작. 그 시각을 놓치면 다시 할 수 없는 일만 "아직 안 됨"으로 판정 |
| 언어 | 사용자의 언어 | 프롬프트만 기본 영어(OV170-261) |
| 강제 수준 | Skill 지시와 계약 시험. 훅과 새 CLI 명령 없음 | 요청 범위가 `wrap-up` Skill. 시험의 증명 범위는 문구 존재까지, 실제 답변은 미증명 |

범위 밖: `wrap-up`을 부르지 않은 일반 답변, PC를 직접 끄는 동작, AI 작업이 아닌 다른 프로그램의 저장 상태 확인

## 호스트별 상태

- Claude: 데스크톱 앱은 다른 세션 목록 도구(`mcp__ccd_session_mgmt__list_sessions`, `state` 값 `working`·`needs_input`)를 2026-12-24 실제 호출로 확인. CLI는 미검증
- Codex·Antigravity: 다른 세션 목록 도구 미검증. 대안은 "먼저 확인" 답과 사용자가 볼 곳 안내
- Skill 본문에는 특정 앱의 도구 이름 없이 "the host's session list"로 표기. 세 호스트가 같은 본문을 쓰기 때문

## 구현 1단계: 본문 수정

대상: `harness/skills/wrap-up/SKILL.md`. 진입 조건: 최신 `develop`, OV170-261 병합 상태(충족)

1. 머리말 `description`의 `with a prompt to start it.`를 `with a prompt to start it, and say whether the computer can be turned off.`로 변경
2. 7절 마지막 문장의 `only the prompt below follows`를 `only the prompt and the power-off notice below follow`로 변경
3. 8절의 `It is the last item of the reply. Give it with either verdict;`를 `Only the notice from section 9 follows it. Give it with either verdict;`로 변경
4. 8절의 첫 문장 `End every wrap-up with one copy-ready prompt`를 `Give every wrap-up one copy-ready prompt`로 변경
5. 파일 끝에 아래 9절을 그대로 추가

````markdown
## 9. Say whether the computer can be turned off

End every wrap-up with this notice, after the prompt. Nothing follows it. Section 7 answers for this
session; this notice answers for the whole computer the user is at. The user may act on it at once,
so check again right before the reply. Only look: never message, stop or close another session.

| What you find | Effect |
| --- | --- |
| This session has a job running on this computer, or a result that is not saved | Not yet |
| Another AI session or worker on this computer is working, by the host's session list | Not yet; name it |
| A needed result exists only in a temporary folder that a restart may clear | Save it first, otherwise not yet |
| Another session only waits for the user's answer | No blocker; name it |
| Work that runs elsewhere, such as CI or a cloud session | No blocker; say that it continues |
| A scheduled run on this computer | No blocker, unless missing its time loses something that cannot be redone; give its time |
| The host cannot show other sessions, or this session runs on another computer | Check first; say what to look at |
| Scheduled runs cannot be listed, another AI app is open whose sessions you cannot see, or any check failed or did not run | Check first; say what to look at |

When several rows apply, "not yet" wins over "check first", and either one wins over yes.

Start with exactly one of these banners, in the user's language. Red means yes and nothing else, so
that the user can spot it; never use red for the other two.

```text
🔴🔴🔴🔴🔴🔴🔴🔴🔴🔴🔴🔴🔴🔴🔴🔴

# 🔴 Yes, you can turn off the PC now 🔴

🔴🔴🔴🔴🔴🔴🔴🔴🔴🔴🔴🔴🔴🔴🔴🔴
```

- `# 🟡 Do not turn off the PC yet 🟡`: name each blocker, what turning it off now would lose, and
  how the user can see that it has finished.
- `# 🟡 Check this before you turn off the PC 🟡`: name what you could not see and where to look.

Print the banner as normal text, not in a code block. Below it, in a few short lines, give only what
applies: what you checked, what continues while the computer is off, and what waits until it is on
again, with the time and any deadline. Speak only for AI work; do not claim that other programs are
saved. Never answer yes from memory or a guess.
````

## 구현 2단계: 사본과 설명 맞추기

1. 본문 사본 세 곳에 같은 바이트 복사: `harness/plugins/aigent-hive/skills/wrap-up/`, `harness/template/.agents/skills/wrap-up/`, `harness/template/.claude/skills/wrap-up/`
2. `harness/skills/wrap-up/agents/openai.yaml`의 `default_prompt` 끝을 `give a prompt I can send to the new session, and end by telling me whether I can turn off this computer.`로 변경. 플러그인과 `.agents` 사본 동일하게. `short_description`은 그대로이므로 `crates/hive-projection/src/lib.rs` 변경 없음
3. `harness/skills/catalog.yml`의 `wrap-up` 설명 끝에 1단계 1번과 같은 구절 추가
4. 본문 SHA-256(LF 기준)을 `harness/template/.hive/config/active-skills.yml.jinja`와 `tests/fixtures/skills/routes/explicit-wrap-up.json`의 `wrap-up` `content_digest`에 기록
5. `python scripts/check-agent-directives.py` 결과에서 바뀐 승인 관련 줄 검토 뒤 `--update-approval-mentions` 실행(`harness/approval-mentions.json`)
6. `docs/skills.md`의 `wrap-up` 줄, `docs/releases/0.17.0.md`의 SCOPE-68 영어·한국어 줄, `docs/releases/0.17.0.subscriber.ko.md`의 `wrap-up` 줄에 PC 종료 안내 추가. 새 SCOPE 번호 없음
7. `python scripts/repin-fact-sources.py`로 사실 문서의 출처 지문 갱신

수정 금지: `hive run auto-handoff` 동작, 6절 인계 항목, 다른 Skill 본문

## 시험

`tests/conformance/contracts/test_hive_skills.py`의 `test_wrap_up_finishes_running_work_and_ends_with_one_verdict` 수정

- PT-1 바뀐 문장 교체: 기존 `End every wrap-up with one copy-ready prompt in a fenced code block`, `It is the last item of the reply. Give it with either verdict`를 새 문장으로
- PT-2 순서: `## 9.`가 `## 8.` 다음이며 마지막 `## ` 제목
- PT-3 필수 문장: `End every wrap-up with this notice, after the prompt. Nothing follows it`, `never message, stop or close another session`, `Red means yes and nothing else`, `Never answer yes from memory or a guess`, 세 배너 제목
- PT-4 색: `# 🔴` 제목은 1개, `# 🟡` 제목은 2개
- PT-5 옛 문장 `It is the last item of the reply` 부재

실행 명령과 기대 결과:

- `python -m unittest tests.conformance.contracts.test_hive_skills tests.conformance.contracts.test_skill_routing tests.conformance.contracts.test_static_contracts`: 전부 통과
- `python scripts/dev-check.py quick`: 통과

## 실제 확인

번호 시험판 설치 뒤 Claude 데스크톱 앱에서 두 번

1. 다른 세션이 일하는 중 `wrap-up` 호출: 🟡 "아직" 배너와 그 세션 이름
2. 모두 멈춘 뒤 호출: 프롬프트 다음 🔴 배너, 그 뒤 다른 내용 없음

Codex는 한 번 호출해 결과 기록. Antigravity는 자동 실행 금지 규칙에 따라 미검증으로 기록

## 완료와 복구

- 완료 기준: 1·2단계와 시험 통과, 구현 기록 `docs/research/overhaul/OV170-267.md` 작성, `develop` 병합. 실제 확인은 시험판 설치 뒤 남은 범위로 표시
- 되돌리기: 구현 커밋 되돌리기. 저장 형식과 사용자 데이터 변경 없음
- 중단 조건: 8절이나 7절의 문장이 위 내용과 다르면 구현 전에 이 설계부터 수정
- 권한: 구현·시험판까지 추가 승인 불필요. 정식판은 기존 `gate/release-approval` 적용
