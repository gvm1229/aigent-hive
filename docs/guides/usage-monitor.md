# 사용량 모니터

AI 앱의 사용량을 재고, 기준 도달과 초기화를 알리고, 지금 할 만한 작업 크기를 추천하는 기능. 진행 중인 작업과 사용자가 직접 시킨 일은 남은 0%에서도 계속. Hive가 제한하는 것은 스스로 시작하는 새 자동 작업뿐([ADR-0032](../decisions/ADR-0032-usage-monitor-only.md)).

## 사람이 읽는 결과

- 설정한 한국어·영어에 맞춘 짧은 결과와 다음 행동 표시
- 기준 변경 예: 30% → 10%의 이전·새 기준 표시
- 자동 도구·Skill·훅의 기계 판독에는 기존 `--output json` 유지, 사람용 명령에서는 생략

## 대상 분류

| 대상 | 사용량 모니터 | 기준 |
| --- | --- | --- |
| `.hive/config/harness.toml` 보유 Hive 프로젝트 | 활성 | 전역과 프로젝트 기준 중 더 높은 값 |
| `hive-source.json` 보유 Aigent Hive 소스 | 활성 | 전역 |
| 자체 `AGENTS.md`만 보유한 프로젝트 | 비활성 | 없음 |
| 빈 폴더 | 비활성 | 없음 |

Hive를 쓰지 않는 폴더에는 상태 파일과 세션 설정 생성 0건. 프로젝트 기준 요청을 전역 변경으로 해석 금지.
사용량 모니터가 비활성인 폴더에서도 `quick-answer`, 프롬프트 개선, 사용자 지식처럼 프로젝트 상태가 필요 없는 Skill은 그대로 사용.

## 사용량 확인

```text
hive usage check --target <폴더> --host <앱> --session-id <세션 ID> --process-id <프로세스 번호> --user-root <사용자 폴더> --output json
```

- 측정값, 기준 도달 여부, 추천을 표시. 기준 아래, 남은 0%, 측정 없음에서도 종료 코드 0
- 측정 없음: `hive.usage-observation-warning`. 결과의 `missing_windows`·`observation_cause`·`next_action`에 빠진 한도, 원인, 해결 방법 표시
- 정책이 확인 도중 바뀌면 `hive.usage-policy-changed`(종료 코드 3). 다시 실행
- 통과는 자동 작업의 허가가 아님. 자동 작업은 아래 "자동 실행 허가 검사" 담당
- 이 저장소의 에이전트 작업 전 확인은 [지침 07](../../.agents/directives/07-installed-usage-monitor.md) 적용

## 기준

기준은 항상 남은 비율. 기준 하나가 알림 기준이자 새 자동 작업의 하한.

- 도구마다 5시간 한도 `five_hour_remaining_percent`와 주간 한도 `weekly_remaining_percent`(각 0~99, 기본 20). 저장 위치 `usage_monitor.tools.<도구>`
- 설정: `hive setup --scope user --section usage`가 고른 도구마다 두 기준을 질문
- 명령: `hive usage monitor set --tool <claude|codex|antigravity> --limit <five-hour|weekly> --threshold <n>`
- 모든 도구의 기준을 한 번에 변경: `hive usage threshold --user-root <사용자 폴더> --remaining-percent <0..99>`
- 프로젝트 기준: `hive usage threshold --target <프로젝트> --remaining-percent <0..99>`. 전역보다 높일 수만 있음. 예: 전역 20%, 프로젝트 40%이면 40% 적용
- Claude 화면은 사용한 비율을 표시. 남은 20%는 Claude 화면의 80% 사용. Codex와 Antigravity는 남은 비율 그대로
- 이전 설정: `tools` 항목이 없는 도구는 저장된 `host_windows` 값, 그것도 없으면 `threshold_remaining_percent`를 두 한도에 적용. 0.16.1까지의 이름 `stop_remaining_percent`로 저장된 값은 갱신 때 백업 뒤 새 이름으로 이전(OV170-302)

## 막혔을 때 진행하기

기준에 닿으면 Hive는 새 하위 에이전트와 세션의 시작을 한 번 보류하고 한도 이름, 남은 양, 기준, 초기화 시각을 설정한 언어로 안내. 그래도 진행하려면 에이전트에게 "진행해"라고 말하면 됨. 처음부터 직접 시킨 시작이면 에이전트가 되묻지 않고 허락을 기록한 뒤 다시 시작.

```text
hive usage monitor continue --session <세션 ID> [--host claude|codex|antigravity] [--paid-ok]
```

- 범위: 그 세션만, 모든 폴더에서 사용 가능. 걸린 한도(모델별 한도와 프로젝트가 높인 기준에 걸린 한도 포함)는 그 초기화까지, 나머지는 5시간 한도의 초기화까지(시각을 모르면 5시간)
- 효과: 하위 에이전트·세션 시작 훅과 `hive usage authorize` 통과(`hive.usage-user-go-ahead`), 하한 안내와 마무리 알림 중단
- 다 쓴 한도: 유료 사용이 될 수 있어 한 번 더 확인. 사용자가 그래도 진행하라고 하면 `--paid-ok`
- 자리 예약(`hive session slot claim`)도 같은 허락으로 통과(OV170-334): 자리 수 줄임 `hive.slot-usage-limit`, 큰 작업 `hive.slot-task-too-large`, 어려운 작업 미룸 `hive.slot-task-deferred`, 모델별 한도 `hive.slot-model-limit`. 거부 답의 `data.held_by`에 걸린 한도·남은 양·초기화 시각, `data.go_ahead_command`에 실행할 명령 표시. 허락한 작업은 난이도를 낮추지 않고 처음 요청한 대로 시작. 어느 보류든 사용자의 허락으로 통과한 예약은 `data.user_go_ahead`가 `true`
- 통과하지 않는 것: 디스크 여유 공간 확인, 사용자가 정한 작업자 수 상한, 지휘 세션 하나 규칙, 1단계 모델의 작업자 사용 금지, 구독 한도가 없는 계정의 자리 상한

### 승인한 작업은 다시 묻지 않음

계획, 설계, 구현을 승인하면 에이전트가 그 말을 작업 번호와 함께 기록. 그 뒤로 사용량이 빠듯해도 같은 작업을 미루거나 다시 묻지 않음(OV170-461).

```text
hive usage monitor approve --target <저장소> --task <작업 번호> --approval "<사용자가 한 말>" [--stop-at <0..99>]
hive usage monitor approvals --target <저장소>
hive usage monitor revoke --target <저장소> --task <작업 번호>
```

- 유효 기간: 작업을 `done`으로 끝내거나 사용자가 `revoke`로 거둘 때까지. 한도 초기화, 새 세션, 다른 작업 폴더, 지휘 인계 뒤에도 유지
- 범위: 그 저장소의 그 작업 번호만. 재시도, 검토, 수정은 같은 작업. 다른 작업은 전과 같이 보류
- 통과하는 보류: 위의 자리 예약 네 가지와 5시간 한도 초기화 대기(`hive.usage-auto-wait-reset`). 난이도도 낮추지 않음
- 그대로 묻거나 멈추는 것: 다 쓴 한도의 유료 사용, 사용자가 정한 하한, 디스크 여유 공간, 작업자 수 상한, 모델 규칙
- "진행하되 35% 남으면 멈춰": `--stop-at 35`. 계정의 한도 하나라도 그 값 이하가 되면 `hive.usage-approval-stop`으로 멈추고 한 번 질문
- 기록 위치: 자리 기록 폴더의 `approvals/`. 없거나 손상된 기록은 승인으로 치지 않음

## 제안과 제한 끄기

"사용량 제안 꺼 줘"처럼 말하거나 `usage-monitor` Skill 호출. 직접 실행하는 명령:

```text
hive usage monitor set --advice off --automatic-limit off
```

| 옵션 | 끄면 |
| --- | --- |
| `--advice off` | 추천, 세션 안의 하한 안내, 마무리 알림 중단 |
| `--automatic-limit off` | 남은 0%에서도 새 자동 작업의 보류 없음 |

- 따로 또는 함께 사용. 다시 켜기는 `on`
- `--session <세션 ID>`를 붙이면 그 세션만, 없으면 모든 세션. 세션의 선택이 전체 설정보다 우선
- 측정과 Discord의 하한·초기화 알림은 유지
- 저장 위치: `usage_monitor.advice_enabled`, `usage_monitor.automatic_limit_enabled`

## 이 세션만 끄기

Hive 프로젝트에서 이 세션의 사용량 확인 전체를 끄는 방법.

```text
hive usage session --target <폴더> --host <앱> --session-id <세션 ID> --process-id <프로세스 번호> --user-root <사용자 폴더> --action disable --confirm-session-disable
```

다시 켜기는 `--action enable`. 다른 세션과 다른 프로세스에는 미적용. 끈 세션은 자동 작업의 하한 확인도 통과(`hive.usage-session-bypassed`). 세션 ID 원문은 저장 제외.

## 자동 작업의 제한(auto)

남은 양과 초기화까지 남은 시간을 비교해 자동으로 도는 작업의 수(0–3)와 크기를 결정. 직접 시킨 일에는 추천 한 줄만 표시.

- 다섯 상태: `defer-large`(주간 한도가 시간보다 빨리 줄어듦, 1자리·작은 일만), `large-now`(5시간 한도 넉넉, 3자리), `wait-reset`(5시간 한도가 적고 30분 안에 초기화, 0자리·초기화 뒤 재개), `small-only`(5시간 한도 부족, 1–2자리), `normal`(긴 한도만 있음, 3자리)
- 새 자동 작업의 시작이 0건인 때: 정한 기준 도달(`hive.usage-auto-threshold`), 긴 한도(주간, Codex 30일 한도 포함)의 남은 5% 이하(`hive.usage-auto-weekly-floor`, 5% 미만의 주간 기준을 정했으면 그 기준 적용), 소진(`hive.usage-auto-exhausted`), 곧 초기화(`hive.usage-auto-wait-reset`). 크레딧이나 추가 요금으로 하한 이동 0건
- 측정 없음: 잴 수 없는 환경이면 세 앱 모두 한 번 알린 뒤 시작(아래 "사용량을 잴 수 없는 환경의 한 번 알림"). 손상된 값, Claude의 전달을 기다리는 세션은 새 작업자 자리, `msg` 흐름 단계, 하위 에이전트 허가 0건. `hive run resume`은 경고 뒤 계속
- 프로젝트 기준이 전역보다 높으면 그 값이 그 프로젝트의 주간 하한(`weekly_floor_source: project`)

조절값(`usage_monitor.auto`, 도구별 `usage_monitor.tools.<도구>.auto`로 덮어쓰기 가능). 변경: `hive usage monitor set [--tool <도구>] --auto weekly_floor_percent=10`. 범위 밖이나 모르는 키는 거부하고 파일 유지:

| 키 | 기본 | 범위 | 뜻 |
| --- | --- | --- | --- |
| `pace_margin` | 0.10 | 0.00–0.50 | 남은 양과 남은 시간의 차이를 "빠듯"으로 보는 폭 |
| `large_task_floor` | 0.40 | 0.05–0.95 | 5시간 한도가 이 비율 이상이면 큰 작업 가능 |
| `reset_soon_minutes` | 30 | 1–120 | 이 시간 안의 초기화는 기다림 |
| `weekly_floor_percent` | 5 | 0–99 | 긴 한도의 자동 작업 하한 |
| `unknown_pace_slots` | 2 | 0–3 | 길이를 모르는 한도가 있을 때 자리 상한 |
| `max_slots` | 3 | 1–3 | 자리 상한 |

결과 위치: `hive usage check`와 `hive usage status`의 `data.auto`(상태, 허용 자리, 작업 크기, 한도별 판정, 이유 코드)와 `data.auto_notice`(사용자용 추천). 측정이 없을 때는 `measurement_class`(`no-measurement-target`·`invalid`·`temporary-failure`)와 근거 문장 `basis`.

### 지금 할 일의 추천(OV170-257)

다섯 판정을 사용자가 할 일로 바꾼 한두 문장. 순서는 남은 양, 지금 할 만한 작업 크기, 초기화 시각, 시키신 일은 그대로 진행. 추천은 안내일 뿐이며 직접 시킨 일의 차단 0건.

| 판정 | 추천 |
| --- | --- |
| `large-now` | 지금 큰 작업 진행 |
| `normal` | 평소대로 진행 |
| `small-only` | 작은 작업부터 |
| `defer-large` | 큰 작업은 미루고 작은 작업만 |
| `wait-reset` | 급하지 않은 작업은 초기화 뒤에 |

- 정한 기준이나 하한에 닿은 한도: 속도 판정과 관계없이 큰 작업 추천 제외. 주간 한도는 `defer-large`, 5시간 한도는 `small-only`, 다 쓴 한도는 `wait-reset`의 추천 사용
- 보이는 곳: `hive usage monitor status`(`tools[].recommendation`), `hive usage status`·`hive usage check`(`data.auto_notice`), 세션 시작 안내, Discord 하한 알림의 `💡` 줄(짧은 문구)
- 세션 시작 안내의 반복: 도구마다 판정이 바뀐 때만 다시 표시. 기록 `.hive/runtime/usage-readings/tools/recommendations.json`
- 추천 없음: 측정값 없음, 15분이 지난 값, 초기화 시각 미상 또는 경과, 있어야 할 한도의 값 누락

### 마무리 알림(OV170-258)

한도를 다 쓰기 전에 Hive가 AI 에이전트에게 작업을 줄이고 마무리해 달라고 부탁하는 글. Claude Code, Codex, Antigravity의 공식 훅으로 글만 전달하며 도구와 요청은 그대로 동작. **부탁이며 보장이 아님.** AI 에이전트가 따르지 않을 가능성 있음. 실제 효과는 Claude Code의 세션 10회 중 10회에서 확인, Codex와 Antigravity는 아직 미확인.

| 단계 | 때(기본값) | 부탁 | 반복 |
| --- | --- | --- | --- |
| 1 줄이기 | 남은 20% | 새 큰 작업과 하위 에이전트 시작 자제, 지금 작업 끝내기 | 세션당 한 번 |
| 2 마무리 | 남은 3% | 새 단계 없이 저장과 인계 기록 뒤 턴 종료, 초기화 시각 안내 | 작업이 이어지면 10분 간격 |
| 3 유료 사용 | 포함된 한도를 다 쓴 뒤에도 작업이 이어질 때 | 멈추고 유료 사용 가능성을 알린 뒤 계속할지 질문 | 작업이 이어지면 10분 간격 |

- 확실한 방법: 돈이 나가지 않게 하려면 계정의 유료 사용 끄기. Claude는 Settings > Usage에서 끄기와 월 한도 설정([공식 안내](https://support.claude.com/en/articles/12429409-extra-usage-for-paid-claude-plans)). Codex는 ChatGPT의 Settings > Usage에서 자동 충전을 끄면 새 구매만 중단되고 이미 가진 크레딧은 계속 쓰일 수 있음([공식 안내](https://help.openai.com/en/articles/12642688-using-credits-for-flexible-usage-in-chatgpt-freegopluspro-sora)). Antigravity는 Settings > Usage의 Enable AI credit overages 끄기([공식 안내](https://antigravity.google/docs/plans))
- 사용자의 말 우선: 세션에서 계속하라고 말하면 계속. 이때 에이전트가 `hive usage monitor continue --session <id>`를 실행해 그 세션의 초기화 전까지 같은 알림 중단. 1·2단계에서 계속하라고 한 경우 3단계의 유료 사용 질문은 한도를 다 쓴 뒤 따로 전달
- 하위 에이전트: 결과만 돌려주고 끝내 달라는 부탁으로 변경
- 쓰는 값: 15분 이내 측정값, 또는 초기화 전의 다 쓴 값. 값이 없거나 오래되면 알림 0건
- 유료 사용 표시: 유료 사용이 켜졌다고 확인된 때만 "쓰이는 중", 모르면 "쓰일 수 있음". 꺼졌다고 확인되면 3단계 대신 2단계
- 앱: 저장한 선택이 없으면 고른 세 앱 모두(OV170-441). 이전 시험판에서 Claude Code만 저장했으면 그 선택 유지, 아래 설정 명령으로 추가

| 앱 | 전달하는 때 | 전달하지 않는 곳 |
| --- | --- | --- |
| Claude Code | 도구 묶음이 끝날 때 | 사용량 값이 없는 세션 |
| Codex | 도구 하나가 끝날 때. Codex의 `/hooks`나 `Settings > Hooks`에서 Hive 훅을 허락한 뒤에만 | 허락 전, 웹 검색처럼 Codex가 훅을 실행하지 않는 도구만 쓰는 동안. 백그라운드 측정이나 `hive usage monitor status --refresh`가 15분 안에 잰 값이 없는 때. Windows에서 데스크톱 앱 없이 CLI만 쓰면 자동 측정이 없어 이 경우에 해당 |
| Antigravity | 한 턴의 두 번째 모델 호출부터, 호출 직전 | 앱과 IDE. 두 곳은 사용량 값을 Hive에 넘기지 않으므로, 같은 계정의 Antigravity CLI가 15분 안에 잰 값이 있을 때만 전달. 지금 쓰는 모델과 다른 묶음(Gemini, 그 밖의 모델)의 값도 제외 |

- Codex의 기다림: 도구가 끝날 때마다 훅 실행. 이 PC의 측정값은 Windows PowerShell 5.1에서 약 0.25초, PowerShell 7에서 약 0.4초이며 대부분 셸을 시작하는 시간
- 바꾸기: `hive setup --scope user --section usage`. 저장 위치 `usage_monitor.wrap_up_reminder`(`early_enabled`, `paid_enabled`, `slow_down_remaining_percent`, `wrap_up_remaining_percent`, `apps`)
- 끄기: 설정 질문, 또는 환경 변수 `HIVE_WRAP_UP_REMINDER=off`. 사용량 모니터 전체를 끄면 함께 중단
- 확인: `hive usage monitor status`의 마무리 알림 줄

### 모델별 한도의 판정(OV170-168)

일부 요금제는 계정 전체 한도 말고 특정 모델만의 한도도 둠. `auto`는 그 한도를 모델 계열마다 판정해 자동 작업의 단계(모델) 선택과 자리 예약에 씀. 직접 시킨 일에는 적용 없음.

- 읽는 곳: 데스크톱 앱의 전달 값(`hive usage relay`)에 든 `Weekly · <모델>` 한도, Codex 답의 한도별 묶음(아래 "Codex 모델별 한도"). 터미널 Claude(상태 줄만 있음)는 읽기 불가
- 결과 위치: `data.auto.model_windows`(항목마다 `family`·`model`·`limit_id`·`pace`·`windows`, `tight`이면 `tight_until_unix_seconds`·`used_up`), 읽을 수 있는 환경인지는 `data.auto.model_windows_readable`
- 모델 계열(`family`): Claude는 모델 이름의 첫 단어(`claude-opus-5-5`·`opus`·`Weekly · Opus` 모두 `opus`), Codex는 모델 이름 전체(소문자). `hive roster models` 답의 `model_family`와 같은 값이라 둘을 이어 읽으면 됨
- 속도 판정(`pace`): 계정 한도와 같은 계산(`pace_margin`). 판정에 따른 자리 예약(`hive session slot claim --model`) 동작. 모델을 바꾸는 `update --model`도 같은 판정:

| `pace` | 뜻 | 자리 예약 |
| --- | --- | --- |
| `spare`·`on-pace` | 여유·적정 | 모델별 상한 없음 |
| `tight` | 이 속도면 초기화 전에 바닥(남은 0% 포함) | 그 모델의 새 예약 거부(`hive.slot-model-limit`). 사용자가 진행하라고 하면 `hive usage monitor continue --session <id>` 실행 뒤 그 한도의 초기화까지 허용(다 쓴 한도는 `--paid-ok` 필요). 아니면 미루거나 허용된 다음 단계의 모델로 예약 |
| `unknown` | 읽지 못함(터미널 Claude, 읽지 못한 묶음, 길이 미상, 지난 초기화 시각) | 제한 없음(OV170-329) |

- 터미널 Claude: `model_windows`에 모든 모델을 덮는 `unknown` 항목 하나(`scope: all-models`, `unreadable: not-readable-here`). "넉넉"으로 보는 경로 없음
- 읽을 수 있는 환경에서 자기 한도가 없는 모델: 모델별 상한 없음(계정 한도의 판정만 적용). Codex 답에 한도별 묶음이 없을 때도 동일
- 거부 문장 끝에 `auto` 상태와 이유 한 줄. 막은 한도의 초기화 시각은 앞 문장에 한 번만 표시하고, 앞 문장에 시각이 없을 때만 이 줄에 추가(OV170-405). 확인할 모델을 사용자가 고르는 선택지는 0.17.0에 없음
- 미확인: 실제 계정의 Codex 한도별 묶음 모양(OV170-185), 데스크톱 전달 값의 판정은 고정 자료 시험으로만 증명

## 자동 실행 허가 검사(OV170-172)

사람이 직접 시키지 않았는데 사용량을 쓰는 일(자동 작업)은 모두 검사 하나를 거침. 검사의 답 없이 자동 작업 시작 0건([설계 "자동 실행 허가 검사"](../plans/orchestrator-skill-design.md#자동-실행-허가-검사7차-ov170-172)).

- 쉬운 설명: 놀이기구 표와 비슷. 표(허가)는 한 사람(세션·프로세스), 한 놀이기구(작업 종류·작업 ID)에 한 번만 쓸 수 있고 60초가 지나거나 규칙(정책)이 바뀌면 못 씀. 직접 시킨 일의 통과와 그 일에서 넘겨주는 다음 일(위임)의 표는 별개
- 명령: `hive usage authorize --kind <종류> --task-id <ID> --target <폴더> --session-id <ID> --process-id <PID>`가 표를 주고(`hive.usage-automatic-authorized`, `data.permit`), 시작 직전에 `hive usage authorize consume --permit <ID> ...`가 표를 씀(`hive.usage-permit-consumed`). 표는 `.hive/runtime/usage-permits/`에 저장, 쓴 표·만료 뒤 12시간 지난 표는 새 표를 줄 때 정리
- 표를 저장하지 못할 때(OV170-368): 검사의 답은 그대로. 통과한 작업은 종료 0으로 시작 가능하고 `data.warning_code`는 `hive.usage-permit-unsaved`, `data.warning`에 파일 위치와 원인. `data.permit`이 비어 있으면 `consume` 없이 한 번 시작. 잃는 것: 나중 검사와 훅이 그 표를 못 봄. 썼다는 기록만 실패하면 표가 만료될 때까지(최대 60초) 쓰지 않은 표로 보임. 측정된 한도의 거부는 그대로 거부
- 작업 종류: `slot`(작업자 자리), `retry`(재시도), `advisor`(검토자·읽기 전용 에이전트), `loop-iteration`(옛 허가 기록을 읽기 위한 이름), `run-resume`(`hive run resume`), `lane`(`hive msg` 중개 작업자, `hive msg flow`의 단계), `scheduled`(예약으로 깨어난 실행), `subagent`(호스트가 띄우는 하위 에이전트·새 세션), `delegation`(직접 요청 뒤의 위임)
- 거부 코드: `auto`의 0자리(`hive.usage-auto-wait-reset`·`hive.usage-auto-weekly-floor`·`hive.usage-auto-exhausted`), 기준 도달 `hive.usage-auto-threshold`, 표 문제 `hive.usage-permit-unknown`·`-used`·`-expired`·`-mismatch`·`-policy-changed`
- 측정 없음(OV170-329): 모든 종류 통과. 표의 `usage_code`는 `hive.usage-observation-warning`, `measurement_trust`는 `unmeasured`, `report_label`은 "사용량 미확인 상태". 손상된 값과 오래된 값도 측정 없음으로 처리
- 세션 자신의 값과 사용자 전역 값이 모두 있을 때: 한도마다 더 늦게 잰 값으로 판정. 쉬던 세션이 다시 보낸 옛 값은 처음 잰 시각으로 취급
- 초기화권으로 한도가 다시 차면 그 한도의 진행 허락 종료. 다시 기준에 닿으면 새로 질문
- 세션 자신의 값이 없을 때: 같은 도구의 사용자 전역 최신 값(15분 이내)으로 판정. 같은 계정의 모든 화면이 한도를 공유하기 때문. 기준을 넘은 Claude 값은 오래되어도 초기화 전까지 유효
- 통과로 남는 것: 사용자가 고른 세션 해제(`hive.usage-session-bypassed`)와 모니터 끔(`hive.usage-disabled`·`hive.usage-preflight-disabled`). 표의 `usage_code`에 기록
- 바뀐 호출부: `hive run resume`은 이 검사를 직접 부르고 실행 허가 기록(`dispatch-authorizations`)을 쓰기 직전에 표를 씀(기록의 `usage_permit_id`). `hive msg flow start|advance|requeue`와 `hive msg ack`은 Hive 프로젝트에서 사용량 모니터가 켜져 있으면 `--session-id`·`--process-id`가 필요하고, 없거나 거부되면 단계 메시지 생성 0건(`hive.msg-flow-usage-session-required` 또는 거부 코드). 거부된 `flow start`의 파일 쓰기 0건
- 도구별 훅: 직접 도구 호출과 요청은 하한 아래여도 멈추지 않고 안내 한 줄(Claude `systemMessage`, Antigravity `PreToolUse`의 `reason`). 하위 에이전트·세션을 띄우는 Claude 도구(`Agent`·`Task`·`Workflow`·`mcp__ccd_session__start_session`·`mcp__ccd_session__hand_off_to_session`)만 판정(OV170-234, 유지관리자 결정 D2): 그 세션의 쓰지 않은 `subagent` 표가 있으면 그 표를 쓰고 통과. 그 밖의 거부 조건은 하나뿐: 실제로 잰 값이 사용자가 정한 선을 넘었고(`hive.usage-auto-threshold`·`hive.usage-auto-weekly-floor`·`hive.usage-auto-exhausted`) 그 한도가 아직 초기화 전. 측정 없음·초기화가 지난 값·5시간 속도 조절만 걸린 경우는 통과와 한 줄 알림. 기록 나이는 따지지 않음(이유: 한 창 안의 사용량은 증가만 가능). `hive usage relay`로 넘긴 데스크톱 값도 사용자 루트의 도구별 기록(`.hive/runtime/usage-readings/tools/claude.json`)에도 저장, 훅의 판정 근거로 사용. `hive usage session --action disable`로 끈 세션은 통과
- 한계: 훅이 없는 호스트(Codex, 훅이 등록되지 않은 Antigravity)와 Antigravity의 하위 에이전트 도구(훅 문서에 이름 없음)는 Skill 문장과 이 검사 명령만으로 지킴. 호스트가 띄우는 하위 에이전트를 Hive가 직접 막지 못함. 훅은 세션만 알고 프로세스는 모르므로 `subagent` 표는 같은 세션의 어느 프로세스든 사용 가능. 전달 값은 에이전트가 넣는 값이라 위조의 완전한 차단은 불가(OV170-175와 동일)

## 구조적 측정 불가 예외(OV170-173)

쉬운 설명: API 키로 쓰는 계정처럼 구독 한도 자체가 없는 계정은 Hive가 잴 사용량이 없음. 재지 못한 사용량을 "넉넉하다"고 볼 수는 없으니 이런 계정의 자동 작업은 기본 차단. 사용자가 "이번 세션에서는 자동 작업을 해도 된다"고 분명히 말하면, 자리 2개까지만 쓰는 좁은 허락(예외)을 줌. 허락은 그 세션에만, 정해진 시간 동안만 유효하고, 그동안 모든 보고에 "사용량 미확인 상태"가 붙음([설계 "구조적 측정 불가 예외"](../plans/orchestrator-skill-design.md#구조적-측정-불가-예외7차-ov170-173-결정-34)).

- 대상(호스트가 알려 준 사실만 근거): Claude 전달 값의 `not_applicable`(데스크톱의 API 키·Bedrock·Vertex·gateway 계정), Codex `account/rateLimits/read`의 `apiKey`·`amazonBedrock`·`gcp` 계정과 상한 없는 지출 한도뿐인 계정. 판정은 `hive usage check`의 `measurement_class`가 `no-measurement-target`인지로만 함
- 대상 아님(`hive.usage-exception-not-eligible`): 측정값이 있는 세션(데스크톱 Code 탭의 구독 계정 포함, 플러그인이 자동 측정), 일시적 실패(`unavailable` 전달, 낡은 상태 줄 기록), 미확인 환경(Team·Enterprise, Antigravity IDE), 세션 해제를 이미 고른 세션. 이때는 측정을 고치는 것이 해결 방법
- 판정 근거 미확인: 터미널 Claude의 API 키·Bedrock·Vertex와 Gemini API 키로 쓰는 Antigravity는 호스트가 "측정 대상 없음"을 알려 주는 경로를 아직 찾지 못함(상태 줄 입력에는 `rate_limits`가 빠질 뿐 계정 종류 필드가 없고, Antigravity 콜백에도 계정 종류 필드가 없음). 확정 전까지 일시적 실패와 같은 쪽(더 엄격한 쪽)으로 처리. 확인한 경로는 [OV170-173 기록](../research/overhaul/OV170-173.md)
- 순서: 먼저 `hive usage exception grant --kind structural-unavailable --preview --session-id <ID> --process-id <PID> [--target <폴더>]`로 미리보기(결과 `hive.usage-structurally-unavailable`, `data.confirm` 확인 지문, 자리 수, 시간, 근거). 사용자가 이 세션에 한해 분명히 허락했을 때만 `... --confirm <확인 지문>`(결과 `hive.usage-structural-exception`). 이어가기·급함·목표 문구는 허락이 아님(세션 해제와 같은 규칙). 지문은 세션·프로세스·정책 지문·근거·시간 설정에 묶여, 그중 하나라도 바뀌면 다시 미리보기
- 효과: 자동 실행 허가 검사(`hive usage authorize`)가 `hive.usage-structural-exception`으로 통과하고 표(`data.permit`)에 `allowed_slots`(= `min(unknown_pace_slots, 2)`)와 `report_label` 기록. 서로 다른 `slot` 작업은 허락 하나당 2개까지, 세 번째는 거부(같은 작업 ID의 재확인은 같은 자리). 자리를 쓰지 않는 작업(검토자 등)도 같은 표시로 통과. 정책·프로젝트 기준 같은 다른 제한은 그대로
- 보고: 허락 중의 모든 지휘 보고와 현황판에 `report_label`("사용량 미확인 상태", 영어 설정은 `usage unconfirmed`)
- 끝나는 조건: 허락 뒤 12시간(설정 `usage_monitor.structural_exception_hours`, 1–24), 정책 변경(하한 등), 유효한 측정 도착(그때부터 일반 규칙), `hive usage exception revoke --session-id <ID>`. 다른 세션·같은 세션의 다른 프로세스(하위 에이전트)·다음 세션은 기록을 쓰지 못함
- 확인: `hive usage exception status --session-id <ID> --process-id <PID>`가 지금 상태(세 결과 코드 중 하나), 쓴 자리 수, 끝나는 시각 표시
- 알림: 허락·종료(만료·정책 변경·측정 도착)·취소 때 `usage-monitor` 경로 Discord 알림 1건씩
- 기록: 사용자 루트 `.hive/runtime/usage-exceptions/<세션 요약값>.json`(호스트, 세션 요약값, 프로세스 번호, 정책 지문, 근거, 허락·만료 시각, 자리 상한, 쓴 자리 작업 요약값, 상태). 세션 ID 원문 저장 없음. 손상되거나 없으면 허락 0건
- 세션 해제와의 차이: 세션 해제(`--confirm-session-disable`, `hive.usage-session-bypassed`)는 그 세션의 확인을 통째로 끄며 자리 상한이 없음. 이 예외는 측정 대상이 없는 계정에만, 자리 2개까지만
- 한계: 전달 값은 에이전트가 넣는 값이라 `not_applicable`을 거짓으로 넣는 일을 완전히 막지 못함. 막는 장치는 사용자의 확인 지문과 자리 상한 2

## 도구별 측정

도구마다 사용량 기록 하나(`.hive/runtime/usage-readings/tools/<도구>.json`, 출처·관측 시각·한도별 잔여량). 15분이 지난 기록과 기록 없음은 "사용량 모름".

| 도구 | 측정 방법 |
| --- | --- |
| Claude Code | Hive 플러그인의 모드(Claude Code가 직접 실행하는 확장 코드)가 터미널과 데스크톱 Code 탭에서 5시간·주간 사용률을 자동 기록. 터미널 2.1.287·데스크톱 2.1.286 이전 버전은 상태 줄 입력. 훅 입력에 `rate_limits`가 있으면 그 값 우선 |
| Codex | 공식 app-server `account/rateLimits/read`. `hive usage monitor status --refresh`와 백그라운드 측정 |
| Antigravity CLI | 상태 줄 사용량 묶음(`-5h`는 5시간, `-weekly`는 주간) |

- Claude 훅: 요청과 도구 실행은 하한 아래에서도 계속하며 안내 한 줄만 표시. 끄기 `HIVE_USAGE_MONITOR_HOOK=off`([훅 동의 예외](../architecture/hook-consent.md))
- Antigravity 훅: `PreToolUse`의 안내 한 줄뿐
- 상태: `hive usage monitor status`와 `hive doctor`의 `data.usage_tools`가 도구마다 기록 출처·나이, 한도별 잔여량·기준 표시
- 한계: 프로젝트별 기준은 도구별 알림에 미반영(사용자 전역만)

## 감지기 수정과 알려진 한계

감지기는 그대로, Codex 값 해석 두 곳만 수정(OV170-170, [설계 결정 33](../plans/orchestrator-skill-design.md)). 비공개 주소·쿠키·OAuth 토큰·화면 읽기 사용 0건.

- 100% 넘게 쓴 경우: Codex `usedPercent`가 100을 넘으면 남은 0%(소진)로 기록. 이전 동작: 형식 오류로 버려져 측정 없음과 같은 취급, 한도를 넘긴 바로 그때 작업 통과 가능. 음수·숫자가 아닌 값은 계속 형식 오류
- 회복 판단: Codex가 주는 공식 신호로만 판단. `ordinaryUsageAllowed`(계정 전체의 "평소 사용 허용" 여부)와 고른 한도의 `rateLimitReachedType`(막힌 이유). 남은 비율이 올랐거나 초기화 시각이 지났다는 짐작으로는 회복 판정 안 함
  - `true`: 허용. 남은 0%인 한도가 있거나 막힌 이유가 함께 오면 모순으로 보고 막는 쪽 우선(`contradiction` 기록)
  - `false` 또는 막힌 이유 있음: 이미 0%인 한도가 막힌 한도. 0%인 한도가 없으면 모든 한도를 0%로 기록(`blocked-with-remaining-quota`). 재개 목표 시각은 막힌 한도의 초기화 시각
  - `null`: 회복 여부 미상. 비율 상승도 회복 판정 근거 아님
  - 필드가 없는 옛 app-server: 지금까지의 짐작 방식 유지, 결과에 `recovery_source: inferred`
- 같은 판단을 두 곳에서 사용: 자동 재개의 초기화 판단과 백그라운드 측정의 한도별 초기화 사건(`reset_windows`). 신호가 있으면 백그라운드 측정도 초기화 시각 경과만으로는 초기화 사건 없음. 앞선 측정이 낡았으면(유효 시간 경과) 그 신호도 비교 대상 제외
- 결과 표시: 허용 결과(`hive.usage-allowed`)의 `data.recovery_source`(`official`·`inferred`)와 `data.recovery`(받은 신호, 막힌 한도, 모순)
- 근거 원문: openai/codex 저장소 `codex-rs/app-server-protocol/schema/typescript/v2/`의 `GetAccountRateLimitsResponse.ts`·`RateLimitSnapshot.ts`·`RateLimitReachedType.ts`(2026-12-16 열람, 마지막 변경 2026-09-02). `ordinaryUsageAllowed` 설명: "Null means unavailable; clients must not infer recovery from percentages or reset times"
- 미확인: Codex가 100 초과 값을 실제로 보내는 빈도(실측 없음)

### Codex 지출 한도(OV170-176)

gateway·업무 공간 계정의 한도: 시간 창(5시간·주간) 대신, 또는 그와 함께 "쓸 수 있는 돈의 한도"(지출 한도). 이전 동작: `primary`·`secondary` 두 시간 창만 읽기, 시간 창이 없는 gateway 계정은 창 형식 오류(`WrongWindows`)로 측정 없음과 같은 취급. 지금: 고른 한도의 `individualLimit`과 `spendControlReached`도 읽기.

- 지출 한도 창: `individualLimit`의 `limit`이 금액이면 남은 비율(`remainingPercent`)과 초기화 시각(`resetsAt`)으로 창 하나를 기록. 이름은 `provider`, 한도 묶음(`quota_pool`)은 `spend-limit`. 시간 창과 다른 묶음이라 서로 부딪히지 않고, 하한은 고른 기준 중 가장 엄한 값. 음수 비율은 한도를 넘긴 것으로 보고 남은 0%, 100 초과는 형식 오류
- `limit`이 `unlimited`: 상한이 없다는 뜻. 스키마 설명대로 호환용 비율(항상 100) 무시, 창 없음. 다른 창도 없으면 창 형식 오류가 아닌 측정 대상 없음(`Unsupported`)으로 기록
- `spendControlReached`가 `true`: 정지 신호. 지출 한도 창을 남은 0%로 기록하고 막힌 한도로 표시(재개 목표 시각은 그 창의 초기화 시각). `individualLimit`이 없으면 모든 창을 0%로 기록. `ordinaryUsageAllowed`가 `true`인데 이 신호가 오면 모순(`allowed-but-spend-control-reached`)으로 보고 막는 쪽 우선. 결과의 `data.recovery.spend_control_reached`에 표시
- `null`: 스키마 설명대로 "알 수 없음". 회복 신호 아님
- 근거 원문: 이 PC의 codex-cli 0.178.0에서 `codex app-server generate-json-schema --out <폴더>` 실행(2026-12-16)으로 만든 `v2/GetAccountRateLimitsResponse.json`의 `SpendControlLimitSnapshot`·`RateLimitSnapshot.spendControlReached`. 모델 제공자 API 호출 0건
- 미확인: 실제 gateway 계정의 응답(이 PC에 gateway 계정 없음, 고정 자료 시험만). 실측은 OV170-185([OV170-176 기록](../research/overhaul/OV170-176.md))

### Claude 지출 한도(OV170-179)

Claude apps gateway를 거쳐 쓰는 계정의 한도: "쓸 수 있는 돈의 한도"(지출 한도)가 붙는 경우 있음. 알리는 곳은 Claude Code 2.1.251 이상의 상태 줄 입력 `rate_limits.spend_limit`. 이전 동작: `five_hour`·`seven_day` 두 시간 창만 읽기, 지출 한도만 있는 gateway 계정은 "첫 응답 전" 오류로 측정 없음과 같은 취급. 지금: `spend_limit`도 읽기.

- 지출 한도 창: `used_percentage`(쓴 비율)와 `resets_at`(기간이 다시 시작되는 시각)으로 창 하나를 기록. 이름은 `provider`, 한도 묶음(`quota_pool`)은 Codex와 같은 `spend-limit`, 창 길이는 기록하지 않음(일·주·월 기간이라 고정 길이가 아님). 시간 창과 다른 묶음이라 서로 부딪히지 않고, 하한은 고른 기준 중 가장 엄한 값
- 100 초과: 공식 문서대로 한도를 넘겼다는 뜻. 남은 0%(소진)로 기록, 형식 오류 아님. 음수·숫자가 아닌 값·지난 `resets_at`은 형식 오류로 차단. 시간 창의 0–100 검사는 그대로
- 금액 필드(`used_usd`·`limit_usd`·`period`, 2.1.284 이상): 읽기·저장 모두 제외. 약 5분 늦게 올 수 있는 추정값이라 판정에는 비율만 사용
- 옛 버전(2.1.251 미만)이나 지출 한도가 없는 계정: `spend_limit`이 없어 기존 동작 그대로
- 근거 원문: 공식 문서 [Status line](https://code.claude.com/docs/en/statusline)의 "Spend limit fields"(2026-12-17 열람). 모델 제공자 API 호출 0건
- 미확인: 실제 gateway 계정의 상태 줄 입력(이 PC에 gateway 계정 없음, 공식 문서 예시 기반 고정 자료 시험만). 데스크톱 앱 Code 탭의 gateway는 `get_usage`가 `not_applicable`이라 여전히 측정 불가([OV170-179 기록](../research/overhaul/OV170-179.md))

### Codex 길이 미상 한도(OV170-177)

Codex는 한도 창의 길이(`windowDurationMins`)와 초기화 시각(`resetsAt`)을 비워 보낼 수 있음(스키마에서 둘 다 "숫자 또는 null"). 이전 동작: 300·10,080·43,200분이 아닌 길이는 창 형식 오류(`WrongWindows`)로 측정 없음과 같은 취급, 초기화 시각이 없으면 낡은 측정(`Stale`). 지금: 버리지 않고 기록.

- 길이 미상 창: 길이가 null·없음·새 값(예: 1,440분)이면 창 하나로 기록. 이름은 `provider`, 한도 묶음은 자리마다 따로(`unknown-cadence-primary`·`unknown-cadence-secondary`), 창 길이는 비움. 5시간·주간 창과 다른 묶음이라 서로 충돌 0건
- 그대로 쓰는 것: 남은 비율, 초기화 시각, 하한(고른 기준 중 가장 엄한 값), 공식 회복 신호(`ordinaryUsageAllowed`·`rateLimitReachedType`)
- 빼는 것: 속도 계산. 창 길이를 모르면 "초기화까지 남은 시간의 비율" 계산 불가. 길이가 숫자여도 Hive가 모르는 길이면 같은 취급
- 초기화 시각 미상: `resetsAt`이 null·없음이면 "초기화 시각 미상"으로 기록. 판정에는 지나지 않는 표시값(9999-12-31 UTC, `UNKNOWN_RESET_UNIX_SECONDS`) 사용, 낡은 측정 취급 없음. 그 값의 날짜 표시 금지
- 초기화 시각 미상 창의 회복: 공식 신호로만 판단. 신호가 없는 옛 app-server에서 남은 비율이 오르면 회복이 아니라 측정 불명(`hive.usage-unknown`) 처리, 자동 실행만 차단. 백그라운드 측정도 이 창의 초기화 시각으로 초기화 사건 짐작 금지
- 계속 형식 오류인 것: 길이 0·음수·문자열, 같은 자리 두 번(예: 300분 두 개), 지난 초기화 시각(`Stale`)
- 기존 300·10,080·43,200분 창은 결과 변화 없음
- 근거 원문: 이 PC의 codex-cli 0.178.0에서 `codex app-server generate-json-schema --out <폴더>` 실행(2026-12-17)으로 만든 `v2/GetAccountRateLimitsResponse.json`의 `RateLimitWindow`(필수는 `usedPercent`뿐). 모델 제공자 API 호출 0건
- 미확인: 실제 계정이 길이 null·새 길이·초기화 시각 null을 보내는 경우(실측 없음, 고정 자료 시험만). 실측은 OV170-185([OV170-177 기록](../research/overhaul/OV170-177.md))

### Codex 모델별 한도(OV170-178)

Codex 답의 `rateLimitsByLimitId`는 한도를 묶음별로 나눠 보내는 자리. 계정 전체 한도는 `codex` 묶음. 다른 묶음은 특정 모델만의 한도(스키마 설명: `normalModelSlug`는 "이 한도 별칭을 설명하는 모델"). 이전 동작: `codex` 묶음만 읽고 나머지는 버림. 지금: 나머지 묶음을 모델별 한도로 기록.

- 기록 위치: 감지 결과의 `model_windows`. `hive usage check`가 허용할 때의 답 `data.model_windows`에도 표시. 묶음이 없으면 이 칸 자체가 없음(기존 결과와 동일)
- 묶음마다 담는 것: 묶음 이름(`limit_id`), 한도 이름(`limit_name`, Codex `limitName`), 모델(`model`, Codex `normalModelSlug`), 창(`windows`, 계정 한도와 같은 규칙: 5시간·주간·길이 미상·지출 한도), 정지 신호(`rate_limit_reached_type`, `spend_control_reached`)
- 정지 신호가 온 묶음: 그 묶음의 창만 남은 0%로 기록. 계정 한도에는 영향 없음
- 읽지 못한 묶음: 버리지 않고 이유(`unreadable`)와 함께 빈 창으로 기록. 이유 값: `malformed`(형식 오류), `limit-id-mismatch`(묶음 이름과 `limitId`가 다름), `plan-mismatch`(요금제가 계정과 다름), `stale`(지난 초기화 시각), `wrong-windows`(창 모양 오류), `no-windows`(창 없음). 읽지 못한 한도는 "넉넉"이 아니라 "알 수 없음"([설계 결정 26](../plans/orchestrator-skill-design.md)). 계정 한도 읽기는 그대로 성공
- 답 전체를 거부하는 경우: 묶음 이름이 비었거나 128자를 넘거나 줄바꿈 같은 제어 문자를 담으면 형식 오류, 묶음이 32개를 넘으면 답이 너무 큰 것으로 처리. 이유: 안전하게 보여 줄 수 없는 답
- 계정 판정에는 미사용: 사용량 확인의 허용·차단, 증거 요약값(`evidence_digest`), 백그라운드 측정은 계정 한도만 사용. 모델별 판정은 위 "모델별 한도의 판정(OV170-168)"
- 근거 원문: 이 PC의 codex-cli 0.178.0에서 `codex app-server generate-json-schema --out <폴더>` 실행(2026-12-17)으로 만든 `v2/GetAccountRateLimitsResponse.json`의 `rateLimitsByLimitId`("`limit_id`별 묶음 보기")와 `RateLimitSnapshot.limitName`·`normalModelSlug`. 모델 제공자 API 호출 0건
- 실제 계정 확인(2026-12-17, 이 PC의 Plus 계정, `account/rateLimits/read` 1회, 읽기 전용): `rateLimitsByLimitId`에 `codex` 묶음만 옴(`limitName`·`normalModelSlug`는 null). 그 답은 고정 자료 `crates/hive-cli/src/usage/testdata/codex-0.178.0-plus-rate-limits.json`(계정 ID 제거, OV170-177과 공용)으로 시험. `codex` 외 묶음의 실제 모양은 미확인, 스키마 기반 고정 자료 시험만으로 출하([OV170-178 기록](../research/overhaul/OV170-178.md))

### Claude 플러그인의 자동 측정(OV170-245)

Hive의 Claude 플러그인에 든 모드가 Claude Code에서 사용률과 초기화 시각을 직접 받아 이 컴퓨터의 `hive` 명령에 전달. 에이전트의 숫자 옮겨 적기가 없어 지역 측정으로 취급.

- 시점: Claude의 차례가 끝날 때, 한도 값이 1%포인트 움직일 때, 셸 도구 호출 직전(30초에 한 번까지)
- 넘기는 값: 세션 ID, Claude Code 버전, 프로젝트 폴더, 5시간·주간·지출 한도의 사용률과 초기화 시각. 대화 내용·로그인 토큰 미사용, 네트워크 요청 없음
- 값이 없으면 미전달(첫 응답 전, 구독이 아닌 계정). 없는 한도의 0% 추정 금지
- 작업 폴더(worktree) 세션의 값은 원래 저장소에도 기록(이유: 작업자 자리의 기준은 원래 저장소)
- 제외: 모델별 주간 한도(모드의 미제공 값), 데스크톱의 WSL 세션, 모드를 막은 환경(`disableAllHooks`, 관리자 정책, 신뢰하지 않은 폴더)
- 확인 범위: macOS 데스크톱 앱 2.1.354에서 값 수신 확인(2026-12-22). Windows·Linux 데스크톱은 공식 문서 근거만 있고 실측 없음

### 백그라운드 측정의 도구별 범위(OV170-251)

백그라운드 측정은 Codex만 직접 측정. 다른 도구는 세션이 실행 중에 Hive에 넘긴 마지막 값(`.hive/runtime/usage-readings/tools/<도구>.json`)을 60초마다 확인. Codex가 꺼져 있어도 계속 확인. 백그라운드 측정 켜기에 Codex 설치는 불필요, 고른 호스트 하나의 같은 버전 설치 기록이면 충분(OV170-232).

| 도구 | Windows | macOS·Linux | 할 수 없는 일과 이유 |
| --- | --- | --- | --- |
| Codex | 이 사용자의 Codex 데스크톱 앱 실행 중 15초마다 직접 측정 | 이 사용자의 `codex` 프로그램(CLI 또는 데스크톱 앱) 실행 중 15초마다 직접 측정 | Windows: 앱 없이 쓰는 Codex CLI 세션의 측정. 이유: 설치된 데스크톱 앱 패키지로 사용 여부 판단. 공통: `codex` 명령을 찾지 못하면 측정 불가(등록 때 저장한 `PATH` 사용) |
| Claude Code | 마지막 값이 하한 이하이면 알림, 초기화 시각 경과 표시 | Windows와 동일 | 세션이 없는 동안의 새 측정. 재려면 Claude 구독 로그인이 필요한데, Hive는 그 로그인의 Anthropic 앱 밖 사용 금지 |
| Antigravity | 마지막 값이 하한 이하이면 알림, 초기화 시각 경과 표시 | Windows와 동일 | 세션이 없는 동안의 새 측정. Hive는 `agy`를 자동으로 실행하지 않고, `agy usage --json`의 답에는 계정·대화 번호 부재. IDE의 값 전달 부재 |

- Codex를 Hive 호스트로 고르지 않은 사용자: 실행 중인 Codex를 측정하지만 값의 저장과 알림 없음(상태 `not-selected`)
- Codex의 측정 조건: `hive usage monitor status`의 `providers` 중 Codex 항목 `measured_while`에 운영체제별 조건과 이유 표시

### 운영체제별 자동 시작(OV170-232)

백그라운드 측정 프로그램(모니터)은 로그인 때 시작, 한 사용자 폴더에 하나만 실행, 실패 종료 뒤 다시 시작. 세션을 멈추는 일은 어느 운영체제에서도 없음([ADR-0032](../decisions/ADR-0032-usage-monitor-only.md)).

| 운영체제 | 자동 시작 방식 | 등록 위치 | 실패 뒤 다시 시작 | 켤 수 없는 경우 |
| --- | --- | --- | --- | --- |
| Windows | 작업 스케줄러의 로그온 작업 | 작업 이름 `AigentHive-UsageMonitor-<16자리>` | 1분 간격 3회 | - |
| macOS | launchd 사용자 에이전트 | `~/Library/LaunchAgents/com.aigent-hive.usage-monitor.<16자리>.plist` | 60초 뒤, 횟수 제한 없음 | 그래픽 로그인 세션이 없는 사용자(SSH 접속만 있는 Mac) |
| Linux | systemd 사용자 단위 | `~/.config/systemd/user/aigent-hive-usage-monitor-<16자리>.service`와 `default.target.wants`의 링크 | 60초 뒤, 10분 안에 시작 4회까지 | systemd 사용자 세션이 없는 환경(systemd를 켜지 않은 WSL, 컨테이너, systemd 없는 배포판) |

- 켤 수 없는 경우의 동작: 켜기 거부와 이유 표시(미리 보기의 `autostart.reason`, 설정 질문의 안내). 다른 자동 시작 방식으로의 대체 없음
- 그때 남는 기능: 세션이 실행 중일 때의 측정과 알림(호스트 훅, `hive usage check`). 없는 것은 세션이 없는 동안의 하한·초기화 알림
- Linux에서 켜는 방법: WSL은 `/etc/wsl.conf`의 `[boot]`에 `systemd=true`. 로그인하지 않은 동안에도 실행하려면 `loginctl enable-linger <사용자>`
- 등록 파일의 소유 확인: Hive가 쓴 내용과 저장된 `PATH` 값만 다른 파일만 Hive의 것으로 판단. 같은 이름의 다른 파일은 시작·삭제하지 않고 켜기 거부
- 끄기(`hive usage monitor disable`): 실행 중인 모니터 종료, 등록 파일과 링크 삭제. 남는 것은 `~/.hive/runtime/usage-monitor/`의 선택·기록·고정 실행 파일
- 저장하는 `PATH`: 켜기를 실행한 셸의 `PATH`. launchd와 systemd는 셸 설정을 읽지 않으므로, 이 값이 없으면 `codex`를 찾지 못함. `codex` 설치 위치를 바꾼 뒤에는 끄고 다시 켜기
- 멈춘 모니터를 다시 시작하는 명령: macOS `launchctl kickstart gui/$(id -u)/com.aigent-hive.usage-monitor.<16자리>`, Linux `systemctl --user start aigent-hive-usage-monitor-<16자리>.service`. 세션 시작 안내 한 줄에 같은 명령 표시
- macOS·Linux의 실행 확인 근거와 실제 컴퓨터에서 남은 확인: [구현 기록](../research/overhaul/OV170-232.md)

- 표시: `hive usage monitor status`의 `providers`에 도구마다 상태(`above-floor`·`below-floor`·`stale`·`no-value`·`unknown`·`not-selected`), 마지막 값의 시각·나이, 한도별 잔여량과 초기화 경과 여부, 할 수 없는 일의 이유(`limitation`), 한 문장 요약(`summary`)
- 알림: 훅과 같은 기록(`notices.json`)을 사용. 같은 하한 도달의 알림은 먼저 본 쪽이 1회. 규칙과 문구는 아래 "Discord 알림"
- 15분이 지난 값: 표시만 하고 알림 0건
- 새 제공자 접속, 호스트 프로그램 실행, 로그인 파일 읽기 없음. 작업 중단 없음
- 제외: 세션이 없는 동안의 Claude Code·Antigravity 새 측정(위 표의 이유)

### 갱신 중 백그라운드 측정과 옛 켜기 기록(OV170-249, OV170-250)

- `hive update`가 백그라운드 측정을 잠시 멈춘 동안 다른 `hive` 명령의 백그라운드 측정 변경 0건. 갱신이 직접 다시 시작
- 이전 갱신이 백그라운드 측정을 끈 채 끝났으면 다음 `hive update`가 다시 켬. 사용자가 직접 끈 백그라운드 측정은 꺼진 상태 유지
- 읽을 수 없는 옛 켜기 기록(정식판 0.14.0–0.16.1과 시험판 14번까지의 형식 포함)은 백업 뒤 `.hive/quarantine/`으로 옮김. 옮긴 위치는 켜기·끄기 결과의 `quarantined`에 표시. 옛 동의는 다시 쓰지 않으므로 켜기에는 새 미리 보기와 동의 필요
- 백그라운드 측정 설정·상태 파일의 쓰기가 끝나지 않은 흔적이 있으면 기록을 옮기지 않고 지금처럼 거부

### 선을 넘은 값의 유효 기간(OV170-240)

- 규칙: Claude에서 사용자가 정한 선을 넘은 측정값은 그 한도의 초기화 시각 전까지 유효. 이유: 한 창 안의 사용량은 증가만 가능
- 선: 정한 기준, 주간 하한, 0% 소진
- 제외: 선 위의 오래된 값(지금도 넉넉하다는 근거 없음), 초기화가 지난 값, Codex·Antigravity
- 새 측정값이 있으면 언제나 새 값 우선. 예: 제공자가 한도를 일찍 풀어 준 뒤의 다음 측정
- 적용: 자동 작업 검사, `hive usage check`·`status`, Claude 훅. 직접 시킨 일은 계속 진행

### 사용량을 잴 수 없는 환경의 한 번 알림(OV170-240)

플러그인도 상태 줄도 값을 주지 못하면 "이 화면에서는 사용량을 잴 수 없어 자동 작업을 멈추지 않음"을 설정 때 한 번, 첫 사용 때 한 번 표시. 위치는 결과의 `data.unmeasured_notice`

- 설정 때: `disableAllHooks`가 켜졌거나, 상태 줄 연결 없이 터미널 Claude Code가 2.1.287보다 오래된 경우
- 첫 사용 때: Claude 세션의 셸에서 그 세션의 `hive usage check`를 실행했는데 측정값이 없는 경우. 플러그인은 셸 명령 직전에 값을 보내므로, 그때 값이 없으면 잴 수 없는 환경
- 표시 제외: 최근 24시간 안에 다른 화면(예: 데스크톱 앱)이 잰 기록, 확인되지 않은 Claude Code 버전
- 자동 작업(OV170-246, OV170-329): 이 알림의 조건과 관계없이 측정값이 없으면 모두 시작. 다른 화면의 기록이 있어 알림이 미뤄졌으면 첫 자동 작업 때 한 번 표시

세 앱 공통의 자동 작업 시작(OV170-329):

| 상황 | 동작 |
| --- | --- |
| 세션의 값은 없고, 같은 앱의 다른 화면이 15분 안에 잰 값 있음 | 그 값으로 판정 |
| 값 없음, 측정 실패, 오래된 값, 한도 일부 누락, 손상된 값 | 시작. "사용량 미확인 상태" 표시 |
| 구독 한도가 없는 계정 | 그 세션의 허락 필요(위 "구조적 측정 불가 예외"). Antigravity는 구분 불가라 값 없음으로 처리 |
| 잰 값이 기준 이하 | 보류. 사용자가 진행하라고 하면 시작(위 "막혔을 때 진행하기") |

- 그대로인 제한: 작업자 수 상한(기본 3), 디스크 기준, 기준에 닿은 측정값. overclock을 켜면 측정값이 없어도 작업자 수 상한 해제
- 데스크톱 앱에서 값 없이 자리를 예약하면 결과의 `data.measure_usage`에 `get_usage` 전달 방법 표시. 선택 사항이며 기다리는 작업 없음. 그 도구가 없는 터미널에는 표시 제외

### 데스크톱 앱의 에이전트 전달 측정(OV170-175)

플러그인 모드가 막혔거나 아직 첫 응답이 없는 데스크톱 세션의 예비 방법(OV170-245 이전의 유일한 방법). 에이전트에게 전달을 권하는 곳은 값 없이 성공한 자리 예약(`hive session slot claim`의 `data.measure_usage`) 한 곳뿐(OV170-240, OV170-329). 앱이 에이전트에게 주는 도구 `get_usage`의 답을 에이전트가 그대로 Hive에 넘김. Hive는 그 값이 진짜인지 증명하지 못하므로 "더 조심하는 쪽으로만" 사용([설계 결정 35](../plans/orchestrator-skill-design.md#에이전트-전달-측정8차-ov170-175-결정-35)).

- 전달: `get_usage` 답 JSON 원문을 표준 입력으로 `hive usage relay --host claude --source ccd.get_usage --session-id <id> --process-id <pid> --stdin-json [--target <폴더>]`. 요약하거나 고친 값은 거부
- 형식 검사: 아는 형식 판(`ccd.get_usage/2026-12-16`, 실제 답 고정 자료 `tests/fixtures/usage-control/ccd-get-usage-max-2026-12-16.json`)만 수용. 모르는 필드, 0–100 밖 비율, 지난 초기화 시각, 모르는 한도 이름, 숫자만 든 요약은 `hive.usage-relay-schema-unknown`으로 거부하고 기록 0건. 이때는 `hive update --check`로 Hive 갱신 확인, 그동안 자동 작업은 측정 없음으로 처리
- 한도 이름: `5-hour limit` → 5시간(300분), `Weekly · all models` → 주간(10,080분), `Weekly · <모델>` → 모델별 주간(계정 판정에는 미사용, 모델별 판정은 OV170-168). 5시간 한도가 시작 전(`percentUsed` 0, 초기화 시각 없음)이면 남은 100%로 기록
- 상태: `ok`만 측정. `not_applicable`은 "측정 대상 없음", `unavailable`은 일시적 실패로 기록하고 앱의 설명 문구 보존
- 시각과 묶음: 받은 순간 Hive 시계로 기록, 120초 동안 유효. 세션 ID와 프로세스 번호에 묶임. 같은 세션의 다른 프로세스나 다른 세션·하위 에이전트의 값은 전달 기록에서 거부(`hive.usage-relay-session-mismatch`). 자동 작업의 판정은 사용자 전역 최신 값으로 계속
- 저장: 한도 이름·비율·초기화 시각·상태만. 요금제 이름·추가 사용량·문맥 창은 검사 대상일 뿐 저장 제외. 저장 위치는 상태 줄 기록 옆 `relayed/` 폴더
- 더 조심하는 쪽으로만: 초기화 전인데 사용률이 직전 전달보다 2점 넘게, 10점 미만으로 줄면 거부(`hive.usage-relay-regression`)하고 직전 값 유지. 10점 이상 줄면 초기화권을 쓴 것으로 보고 수용(OV170-329). 소진(100%)은 즉시 반영. 상태 줄 측정이 함께 있으면 상태 줄 우선, 전달 값이 더 낮으면 그 값 적용
- 자동 작업의 자리: 전달 값만 있는 세션은 자리 최대 `relayed_max_slots`(설정 `usage_monitor.relayed_max_slots`, 1–3, 기본 3, OV170-244 이전 기본 2). 사용자가 켠 overclock 중에는 이 상한 해제
- 사용량 확인(`hive usage check`): 지역 측정이 없으면 그 세션의 새 전달 값으로 판정. 120초가 지나면 사용자 전역 최신 값(15분 이내)으로 판정
- 직접 요청: 전달 없이도 진행(기존 경고 뒤 계속)
- 하지 않는 일: 앱의 비공개 주소·쿠키·인증 파일 읽기, 에이전트가 요약한 숫자 받기
- 한계: 전달 값은 에이전트가 넣는 값이라 위조를 완전히 막지 못함. 막는 것은 "넉넉하다고 속여 더 많이 쓰는 방향"뿐. `extraUsage`가 켜진 계정의 답 형식과 `not_applicable`·`unavailable` 답의 실제 형식은 미확인([OV170-175 기록](../research/overhaul/OV170-175.md))

### 알려진 한계

"측정 불가"는 공식 경로를 다 찾아봐도 값이 없는 경우, "측정 대상 없음"은 구독 한도 자체가 없는 계정, "미확인"은 아직 실제로 확인하지 못한 경우. 미확인은 측정 불가로 치지 않고 확인 전까지 더 조심하는 쪽(일시적 실패와 같은 취급)으로 다룸.

| 경우 | 분류 | 근거 |
| --- | --- | --- |
| Claude 데스크톱 앱 Code 탭(Pro·Max·Ultra) | 측정 가능(플러그인 자동 측정, 예비로 에이전트 전달) | 플러그인 모드가 5시간·주간 한도를 기록(위 "Claude 플러그인의 자동 측정"). 예비 방법은 앱이 에이전트에게 주는 도구 `get_usage`가 5시간·주간·모델별 주간 한도를 줌. 에이전트가 답 원문을 `hive usage relay`로 전달(아래 "데스크톱 앱의 에이전트 전달 측정") |
| Claude 터미널의 모델별 주간 한도 | 측정 불가(`auto`는 `unknown` 표시, 자리 제한 없음) | 상태 줄 입력에 `five_hour`·`seven_day`·`spend_limit`만 있음. `claude --help`에 사용량 명령 없음 |
| Claude API 키·Bedrock·Vertex | 측정 대상 없음 | 구독 한도가 없는 계정. `get_usage`도 `not_applicable` |
| Claude gateway | 터미널은 지출 한도만 측정 가능(OV170-179), 데스크톱은 측정 불가 | 상태 줄 `rate_limits.spend_limit`(2.1.251 이상, 100 초과는 소진). 실제 계정 입력은 미확인. 데스크톱 `get_usage`는 gateway에서 `not_applicable` |
| Claude Team·Enterprise | 미확인 | 도움말 문서상 Team과 좌석제 Enterprise는 5시간·주간 한도가 있고, 사용량 과금 Enterprise는 좌석별 한도가 없음. 상태 줄 문서의 `rate_limits` 대상은 Pro·Max·Ultra뿐. 계정이 없어 실제 답은 미확인([OV170-171 기록](../research/overhaul/OV170-171.md)) |
| Codex API 키 로그인 | 측정 대상 없음 | 구독 한도가 없는 계정(`WrongProvider`) |
| Codex 길이 미상 한도(길이·초기화 시각 null, 새 길이) | 측정 가능(OV170-177). 속도 계산만 불가 | 남은 비율·하한·공식 회복 신호 사용. 실제 계정 응답은 미확인(OV170-185) |
| Codex 모델별 한도(`rateLimitsByLimitId`의 `codex` 외 묶음) | 측정 가능(OV170-178). 모델별 판정에 사용(OV170-168) | 묶음마다 `limitName`·`normalModelSlug`와 창. 이 PC의 Plus 계정에는 `codex` 묶음만 와서 실제 모양은 미확인(OV170-185) |
| Codex gateway 계정(`individualLimit`) | 측정 가능(OV170-176). 상한이 `unlimited`이고 다른 창이 없으면 측정 대상 없음 | `individualLimit`의 남은 비율·초기화 시각, 정지 신호 `spendControlReached`. 실제 계정 응답은 미확인(OV170-185) |
| Antigravity `agy usage --json` | 0.17.0 미사용 | 1.5.32에서 1회 실측(2026-12-17): 대화 없이 4개 묶음의 남은 비율·초기화 시각을 줌. 출력에 계정·대화 값이 없어 측정 원천으로 넣지 않음([OV170-181](../research/overhaul/OV170-181.md)) |
| Antigravity 앱 | Hive는 측정 불가 | 앱 사용은 `agy usage --json`에 보임(2026-12-26 확인). 계정·대화 값이 없어 측정 원천에서 제외. IDE 확장의 별도 실행은 미확인([OV170-186](../research/overhaul/0.17.0-closures-2026-12-28.md)) |
| 한 세션 안 하위 에이전트 각각의 문맥 사용량 | 미확인 | 공식 필드를 찾지 못함 |

확인한 경로(2026-12-16, Windows 11 PC):

| 곳 | 방법 | 결과 |
| --- | --- | --- |
| 호스트 도구 | Claude Code 데스크톱 앱 세션에서 지연 로드 도구 조회(ToolSearch) | `mcp__ccd_session_mgmt__get_usage` 있음. 설명에 5시간·주간·모델별 주간 한도, `not_applicable`(API 키·Bedrock·Vertex·gateway), `unavailable` 구분 |
| CLI | `claude --help`(2.1.337), `agy --help`(1.5.21) | 둘 다 사용량 명령 없음. `agy`는 1.5.22부터 `agy usage` 있음(2026-12-17, 1.5.32에서 확인) |
| CLI 형식 | Codex 0.178.0 스키마는 위 openai/codex 저장소의 생성 스키마로 확인, 지출 한도는 `codex app-server generate-json-schema`(codex-cli 0.178.0, 2026-12-16)로 확인 | `SpendControlLimitSnapshot`(`limit`·`used`·`remainingPercent`·`resetsAt`·`unit`), `spendControlReached` |
| 상태 줄 입력 | 공식 문서 [Status line](https://code.claude.com/docs/en/statusline) | `rate_limits`는 Pro·Max·Ultra 또는 gateway에서만, 모델별 필드 없음, `spend_limit`은 100 초과 가능 |

- 이 표의 환경에서 새 자동 작업은 아래 "앱별 자동 작업의 시작" 규칙 적용. `run-resume`은 경고 뒤 계속. "측정 대상 없음"인 계정은 `hive.usage-structurally-unavailable`로 막히고, 사용자가 그 세션에 한해 허락하면 위 "구조적 측정 불가 예외"로 자리 2개까지 진행

## 백그라운드 측정(Windows)

로그인할 때 시작해 뒤에서 사용량을 재는 프로그램. Codex는 15초마다 직접 측정, 다른 도구는 마지막 값 확인. 알림만 보내며 작업과 앱은 그대로 유지.

```text
hive usage monitor preview --user-root <사용자 폴더>
hive usage monitor enable --user-root <사용자 폴더> --confirm <미리 보기 지문>
hive usage monitor status --user-root <사용자 폴더>
hive usage monitor disable --user-root <사용자 폴더>
```

- 켜기에는 미리 보기의 정확한 지문 필요. 설치나 갱신만으로 새로 켜지 않으며 기존 선택은 유지. 설정의 사용량 모니터나 백그라운드 측정이 꺼져 있으면 미리 보기의 코드는 `hive.usage-monitor-settings-off`. 지문 대신 꺼진 항목과 설정 명령(`hive setup --scope user --section usage`) 표시
- 켜기가 거부될 다른 상황에서도 미리 보기는 지문 대신 이유와 다음 명령을 표시

| 상황 | 미리 보기의 코드 | 다음 명령 |
| --- | --- | --- |
| 자동 시작을 쓸 수 없는 컴퓨터(로그인 화면이 없는 Mac, systemd 사용자 세션이 없는 Linux 등) | `hive.usage-monitor-autostart-unavailable` | `hive setup --scope user --section usage` |
| 실행한 Hive와 같은 버전으로 설치된 앱 없음 | `hive.usage-monitor-version-differs` | `hive update` |
| 전에 시작한 켜기의 중단 | `hive.usage-monitor-activation-unfinished` | `hive usage monitor disable` |
| 이미 켜진 모니터 | `hive.usage-monitor-already-on` | `hive usage monitor status` |

- `status`는 설정 활성 여부와 실제 실행·버전·측정 경로·실패를 따로 표시
- `disable`은 Hive의 예약 작업만 제거. 측정 기록과 실행 파일은 보존

## Discord 알림

- 사용량 모니터의 창·콘솔·대화 상자·알림 배너 표시 없음(모든 OS)
- 알림 경로: Hive 봇 하나가 보내는 Discord 사용량 알림(`usage_monitor.discord.enabled`, 기본 채널 ID `usage_monitor.discord.default_channel_id`, 사용자가 고른 종류만 따로 채널 `category_channels.<종류>`; `usage-monitor` 종류가 따로 없으면 기본 채널). 토큰은 고정 이름 `HIVE_DISCORD_BOT_TOKEN`의 사용자 환경 변수(아래 "봇 토큰을 찾는 곳"). 웹후크 없음. 설정: `hive setup --scope user --section notifications`
- 보내는 사건은 실제로 잰 값에 근거한 것뿐: 하한 도달과 초기화. Codex·Claude·Antigravity 모두 같은 모양. 한도마다 따로 기록해 하한 도달은 한 기간에 1회. 값이 하한 위아래로 오가거나 여러 세션이 값을 보내는 때에도 같은 규칙
- 옛 값 제외(OV170-332): 먼저 잰 값이 나중에 잰 값을 바꾸는 일과 그 값의 알림 0건. 쉬는 Claude Code 세션이 상태 줄로 다시 보내는 값은 마지막 응답 때의 값으로 처리
- 초기화권: 초기화 시각이 그대로여도 남은 양이 한 번에 10점 이상 늘어 하한보다 높아지면 초기화로 처리. 그 뒤 다시 하한에 닿으면 새 알림
- 초기화 알림: 주간 한도는 새 값으로 확인될 때마다 1회. 5시간 한도는 하루에도 여러 번 초기화되므로 그 한도가 하한에 닿았던 때만 1회. 하한에 닿은 한도의 초기화 시각이 지났는데 새 값이 없으면 시각 경과 알림 1회, 그 뒤 도착한 새 값은 알림 제외
- 보내지 않는 것(유지관리자 결정 2026-12-23): 측정 실패, 측정 불가, 백그라운드 측정 상태 확인 불가, 백그라운드 측정 멈춤과 시작 실패. 세 도구 모두. 이런 오류로 작업 중단 0건. 볼 수 있는 곳은 `hive usage monitor status`와 새 세션 시작 안내 한 줄뿐
- 문구(OV170-373): 짧은 제목, 묶음 사이 빈 줄, 한 줄에 사실 하나, 추천은 한 줄. 막대는 10칸이며 내림. 남은 양 50% 이상 🟩, 20% 이상 🟨, 20% 미만 🟥. 숫자는 항상 글자로도 표시. 비율은 모두 **남은** 비율(Claude 화면은 사용한 비율). 모르는 값은 줄 자체를 생략, 5분 넘은 값은 `🕒 측정` 줄 추가. Antigravity는 한도마다 가장 적게 남은 모델 묶음의 이름을 숫자 뒤에 표시. 두 한도가 모두 기준 이하이면 초기화 줄에 한도 이름 표시. 사건 번호와 내부 용어 없음(사건 번호는 상태 명령에서 확인). 기준 때문에 이어가지 않은 실행의 알림은 사용자가 고른 `message_fields`만 추가

  ```text
  ━━━━━━━━━━━━━━━━
  ⚠️ Antigravity 사용량 알림

  ⏱️ 5시간  🟩🟩🟩🟩🟩🟩🟩🟩🟩⬜ 95.4% · Gemini 모델
  📅 주간  🟩🟩🟩🟩🟩🟩🟩🟩🟩⬜ 98.4% · 타사 모델
  🎯 기준  99%

  🔄 5시간 초기화  2026년 12월 27일 일요일 오전 1:57 (5시간 후)
  🔄 주간 초기화  2027년 1월 2일 토요일 오후 9:00 (7일 후)

  💡 작은 작업부터 추천
  ▶️ 시키신 일은 계속 진행
  ```
- 전송은 별도 스레드의 제한 시간 있는 요청. 백그라운드 측정의 지연 없음
- Discord 미설정·전송 실패: 도구별 알림 기록 `.hive/runtime/usage-readings/tools/notices.json`의 `outcome`에 결과 저장. 켜 두었는데 봇 토큰, 보낼 채널, 답할 사람 가운데 빈 값이 있으면 `hive doctor`와 사용자 설정 완료 결과가 빈 값과 채우는 방법 표시(OV170-416, JSON은 `data.discord_missing.values`). 토큰은 존재 여부만 확인, 값 표시 금지
- 저장된 알림 선택 `usage_monitor.popup_enabled`는 Discord 알림 요청으로 해석. Discord 사용량 알림을 켜 두면 이 선택 없이도 전송
- Windows 예약 작업: `conhost.exe --headless`로 백그라운드 측정을 창 없이 시작. `hive update`가 옛 `powershell.exe -WindowStyle Hidden` 예약 작업을 정확히 지우고 새 방식으로 등록
- 옛 백그라운드 측정 사본 교체: 성공한 모든 갱신(`hive update`, 설정 갱신 완료)과 `npm install -g` 뒤 첫 일반 명령이 저장된 백그라운드 측정 버전이 지금 프로그램보다 낮으면 같은 절차(소유 확인·실행 파일 배치·예약 작업 교체·정상 관측 확인)로 교체. 고른 호스트와 무관, 같은 버전의 호스트 설치 기록 하나 필요. 읽기 전용 명령(`--check`·`--help`·`--version`, `doctor`, `check-target`, `knowledge prompt-context`)과 훅은 제외, 더 낮은 프로그램으로의 교체 없음, 실패 뒤 10분 재시도 대기. `hive doctor`의 `data.usage_monitor`와 `hive usage monitor status`의 `program_version`·`monitor_version_matches`로 버전 확인
- 결정 질문에 답할 사람: `usage_monitor.discord.allowed_user_ids`(Discord 사용자 ID 0–8개). `hive discord register` 또는 설정의 "결정 질문에 답할 사람" 단계에서 봇 메시지의 ✅를 처음 누른 사람을 저장. 찾은 ID를 항상 표시. ([OV170-074](../research/overhaul/OV170-074.md))
- 채널 고르기: 봇이 가져온 목록에서 이름으로 선택. 다른 메시지 종류에 이미 고른 채널도 목록에 남기고 다른 글자 색으로 표시
- 메시지 구분: 모든 Hive Discord 메시지 맨 앞에 굵은 구분선(`━━━━━━━━━━━━━━━━`) 한 줄
- 답이 없을 때: `usage_monitor.discord.no_reply_mode`(`auto`·`manual`·`independent`, 없으면 `auto`)와 기다리는 시간 `usage_monitor.discord.decision_wait_seconds`(60–86400초, 없으면 1800초). 설정의 "답이 없을 때"·"기다리는 시간" 단계(30분·1시간·4시간·24시간·분 단위 직접 입력)에서 선택, Discord 알림을 끄면 함께 제거([OV170-075](../research/overhaul/OV170-075.md))
  - 자동: 다른 일은 계속하고, 남은 일이 모두 답을 기다리면 멈춤
  - 직접 승인: 질문마다 답이 올 때까지 모든 작업 정지
  - 독립 작업: 답이 필요 없는 작업을 계속
  - 저장한 선택이 없을 때: 작업 방식이 함께하기면 직접 승인, 나머지는 자동
- Discord 질문([OV170-417](../research/overhaul/OV170-417.md)): `hive discord ask`로 질문 하나와 선택지 2–10개를 보내고 `hive discord wait`로 이모지 답 대기. 세션에서 먼저 답하면 `hive discord answer`가 기록하고 Discord의 메시지도 닫힌 모습으로 변경. 답은 승인과 별개. 컴퓨터마다 자기 질문만 조회. 종료 번호는 `hive discord ask --help`
- 작업자 자리 현황판([OV170-169](../plans/active/0.17.0-usage-auto.md)): orchestrator가 작업자를 나눠 쓸 때 자리 상태를 메시지 1개로 보여 줌
  - 켜기: 설정의 "자리 현황판" 단계에서 켜기(`usage_monitor.discord.dashboard: on`, 기본은 끄기). 채널 순서(OV170-373): `orchestrator` → `loop` → `decision` → `mediation` 채널 → 기본 채널. 채널을 종류별로 나눈 설정(`layout: split`)에서 정해 둔 첫 채널 사용. 모두 없으면 한 번만 알리고 현황판 없이 계속
  - 켜기 전 확인: 켜기 질문, 적용 전 화면, `--dry-run`·`--apply` 결과의 `data.discord_dashboard`가 현황판이 갈 채널 ID를 표시
  - 채널 바꾸기: 대화형 설정의 "Discord 자리 현황판 채널" 질문, 또는 `--answers` 파일의 `usage_monitor.discord.layout: split`과 `category_channels.orchestrator`
  - 내용(OV170-373): 저장소 이름, 자리를 쓰는 작업자 수와 기본 수, overclock 여부, 자리마다 번호·작업 이름·상태·경과 시간·모델. 기본 수를 넘은 자리도 모두 표시. 값이 있을 때만 자동 작업 상태, 한도별 남은 양 막대와 초기화 시각, 작업자 세션의 문맥 사용량(출처 표시) 추가. 파일 내용·절대 경로·계정 이름·지시서 본문 제외
  - 모양: 11번 자리부터는 `#️⃣ 11`. 글이 2000자를 넘으면 문맥 줄, 긴 작업 이름, 뒤쪽 자리 순으로 줄이고 `➕ 외 N명` 표시

  ```text
  ━━━━━━━━━━━━━━━━
  👷 작업자 현황 · aigent-hive
  ⚡ 2명 일하는 중 (기본 3명, overclock 켜짐)

  1️⃣ OV170-370
  🏃 일하는 중 · ⏱️ 42분 · 🤖 Opus 5.6

  2️⃣ OV170-373
  📬 PR 열림 · ⏱️ 2분 · 🤖 Opus 5.6

  🔄 마지막 수정 오후 9:31
  ```
  - 수정: 자리 명령(`claim`·`update`·`release`·`takeover`) 때만 같은 메시지를 고침. 감시 프로그램 없음. 두 수정 사이 최소 60초(`dashboard_min_interval_seconds`, 10–3600초). 간격 때문에 건너뛴 수정은 다음 자리 명령에서 보내고, 마지막 자리 반환·넘겨받기·정지는 바로 보냄. 메시지를 지우면 다음 수정 때 새로 1개 만듦
  - 새 알림: `auto` 상태가 나빠질 때만 1개(`small-only` < `defer-large` < `wait-reset`). 좋아지면 수정만. 사용량을 읽지 못한 때는 새 알림과 현황판의 자동 작업 줄 모두 생략하고 로컬 명령에만 표시(유지관리자 결정 2026-12-23). 주간 하한·소진은 기존 사용량 모니터 알림 1건만 보내고 현황판은 수정만
  - 실패: 수정이 실패해도 자리 명령은 성공. 실패는 결과의 `data.warnings`와 `.hive/runtime/orchestrator/discord-dashboard.json`에 남고, 3번 연속 실패하면 orchestrator가 사용자에게 한 번 알림
  - 언급 막기: 모든 전송과 수정에서 언급 허용 목록이 비어 있고, 작업 ID의 `@`·백틱·링크 문법은 글자 그대로 보임
- 실제 PC 확인 절차: [OV170-053 PC 확인](../research/overhaul/OV170-053-local.md)

### 봇 토큰을 찾는 곳(OV170-418)

launchd와 systemd는 셸 설정 파일을 읽지 않고 모니터를 시작. 그래서 모니터가 토큰을 두 곳에서 차례로 확인

1. 자기 환경 변수 `HIVE_DISCORD_BOT_TOKEN`
2. macOS·Linux만: 사용자의 로그인 셸(`SHELL`)이 내보내는 같은 이름의 변수 하나. 새 터미널과 같은 방식(`-i -l`)으로 셸을 실행하고 최대 10초 대기

| 운영체제 | 토큰을 넣는 곳 | 넣거나 바꾼 토큰을 쓰는 때 |
| --- | --- | --- |
| Windows | 계정의 환경 변수 편집 | 모니터의 다음 시작(예: 다음 로그인) |
| macOS·Linux | zsh `~/.zprofile`, bash `~/.bash_profile`이나 `~/.profile`의 `export` 줄. fish는 `~/.config/fish/config.fish`의 `set -gx` 줄 | 다음 알림. 모니터를 다시 시작할 필요 없음 |

- 찾는 때: 모니터의 시작 때 1회(상태 표시용)와 알림마다 1회. 토큰은 메모리에만 보관. 파일·로그·명령 인자·출력의 기록 0건
- 환경 변수가 우선: `launchctl setenv`나 systemd의 `environment.d`로 넣은 값이 있으면 셸 실행 없음. 그 값의 변경은 모니터의 다음 시작부터 적용
- 못 찾은 경우: 토큰 없음으로 처리, 그 알림은 전송 제외. `hive usage monitor status`의 "모니터가 쓰는 Discord 봇 토큰" 줄과 `state.discord_token.result`에 이유 표시

| `result` | 뜻 |
| --- | --- |
| `environment`·`login-shell` | 토큰을 찾은 곳 |
| `invalid` | 값이 있지만 봇 토큰 형식이 아님 |
| `not-set` | 두 곳 모두에 없음. `export` 없이 넣은 값도 포함 |
| `no-shell` | 실행할 로그인 셸 없음 |
| `shell-timed-out` | 10초 안에 셸의 답 없음 |
| `shell-failed` | 답 없이 셸 종료. 샌드박스 등이 셸 설정 읽기나 변수 출력을 막은 경우 포함 |

- 느리거나 다른 프로그램으로 넘어가는 셸 설정: `HIVE_READING_PROFILE`이 있을 때 그 부분을 건너뛰면 해결. Hive가 이 질문을 할 때만 `1`로 설정
- `hive doctor`와 끝난 사용자 설정: Discord가 켜져 있으면 모니터와 같은 방법으로 확인. 셸의 답이 없으면 "토큰 없음" 대신 "확인하지 못함"으로 표시, 이유는 `data.discord_missing.token_unchecked`
- 그 밖의 Hive 명령과 호스트 훅: 자기 환경 변수만 확인. 셸 실행 없음
