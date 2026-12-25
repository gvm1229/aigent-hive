# overclock 방식 설계

> 대상 버전: 0.17.0
> 종류: 설계 근거 문서(체크박스 없음). 항목: [OV170-197](active/0.17.0-orchestrator-skill.md)
> 기준일: 2026-12-17
> 상태: 유지관리자 결정 4건 반영, 남은 질문 0건. 코드 변경 없음(문서만)
> 작성 환경: Claude Code 데스크톱 앱, Windows 11, `develop` 3087c5207

## 쉬운 요약

overclock은 "잠깐 동안 작업자 수 제한을 푸는 스위치". 평소 지휘 세션(orchestrator)이 띄우는 작업자는 설정에서 고른 수(OV170-187, 기본 3개)까지. overclock을 켜면 그 숫자 제한만 잠시 해제.

위험한 기능이라 안전장치가 기본:

- 켤 때마다 "언제 저절로 꺼지는지"를 전부 보여 줌
- 시간 제한이 항상 있음(기본 4시간, 최대 24시간)
- 사용량 모니터와 디스크 여유 공간 보호가 항상 overclock보다 우선. 둘 중 하나라도 정지 판정이면 overclock도 종료
- 지휘 세션의 주기적인 "아직 살아 있음" 신호가 끊기면 종료
- 켜고 끈 시각과 꺼진 이유를 기록

끝나도 이미 일하는 작업자는 계속 진행. 새 작업자 추가만 중단(디스크 보호 OV170-188과 같은 원칙).

## 유지관리자 결정(2026-12-17)

1. overclock = orchestrator 작업자 수를 잠시 제한 없음으로. OV170-187의 상한을 푸는 것
2. 모양: `hive`가 들고 있는 CLI 스위치 `hive overclock on [--for <기간>] [--task <ID>]`, `off`, `status`와 그것을 부르는 작은 `overclock` Skill. 작업자 상한 검사는 작업자를 띄우기 직전마다 스위치를 다시 읽고, 끝났으면 상한을 넘는 작업자를 거부
3. 끝나는 조건(하나라도 맞으면 끝): 그 작업·목표 완료, 사용자의 끄기, 디스크 여유 공간 10% 기준 도달(OV170-188), 사용량 모니터 정지선 도달, 시간 제한(기본 4시간, `on`에서 최대 24시간까지 선택), 지휘 세션의 임대 갱신 중단. overclock이 사용량 모니터와 디스크 기준을 넘는 경우는 없음
4. 위험 기능: 시작할 때마다 끝나는 조건을 알리고, 시작·끝과 이유를 기록

## 의존과 순서

- OV170-187(작업자 상한 설정): overclock이 푸는 대상. 상한 검사 함수가 그 항목에서 생김
- OV170-188(디스크 여유 공간 보호): 끝나는 조건 하나와 측정 함수
- OV170-157(자리 기록)은 위 두 항목의 선행이라 간접 의존. 상태 파일 위치와 세대 번호가 거기서 생김
- 사용량 모니터의 `auto` 상태·허용 자리 계산(OV170-166)과 정지 판정(OV170-165)은 구현 시점에 있는 그대로 사용하고, overclock 쪽에서는 아래 "사용량 모니터와의 관계"의 구분만 적용. 아직 없으면 지금의 정지 판정(`hive usage check`가 쓰는 판정) 사용. 그래서 계획의 `depends`에서 제외

## 상한 계산

작업자 자리 예약(`hive session slot claim`)이 잠금 안에서 하는 순서:

1. 세대 확인(OV170-157)
2. 디스크 기준 검사(OV170-188). 미달이면 거부
3. 사용량 모니터 허가(OV170-172)와 허용 자리 계산(OV170-166). 정지(허용 자리 0 또는 거부 코드)면 거부
4. overclock 평가: 상태 파일을 읽고 끝나는 조건을 모두 검사. 하나라도 맞으면 그 자리에서 끝 기록을 쓰고 꺼진 것으로 처리
5. 상한 = overclock이 켜져 있으면 "제한 없음", 아니면 설정값(OV170-187)
6. 실제 자리 수
   - overclock 꺼진 상태: 설정 상한과 사용량 모니터 허용 자리 수 중 작은 값(OV170-187 그대로)
   - overclock 켜진 상태: 측정 신뢰 상한이 있으면 그 값, 없으면 숫자 제한 없음. 아래 "사용량 모니터와의 관계" 참조
   - 지금 쓰는 자리가 그 수 이상이면 거부

### 사용량 모니터와의 관계(검토 반영, 2026-12-17)

`auto`의 허용 자리 = min(상태의 자리, 길이 미상 상한, 사용자 `max_slots`, 예외 상한, 3)(orchestrator 설계 "사용량 모니터의 auto 방식", 결정 23). 이 값을 그대로 상한으로 쓰면 최대 3이라 overclock으로도 4번째 작업자 실행 불가. 그래서 각 항을 두 종류로 구분:

| 항 | 종류 | overclock 켜진 상태 |
| --- | --- | --- |
| 상태의 허용 자리가 0(`wait-reset`, 소진, 주간 하한, 사용자 기준) | 정지선 | 그대로 거부, overclock 끝(`usage-stop`) |
| 사용량 미확인 | 측정 없음 | 예약 성공과 "사용량 미확인 상태" 표시, overclock 유지(OV170-329, 2026-12-25 변경) |
| 측정할 한도가 없는 계정(`hive.usage-structurally-unavailable`) 또는 다시 확인 필요(`hive.usage-policy-changed`) | 측정 없음 | 그대로 거부, overclock 유지(OV170-311) |
| 자동 실행 허가 검사의 나머지 거부 코드 | 정지선 | 그대로 거부, overclock 끝(`usage-stop`) |
| 상태의 허용 자리가 1 이상(`small-only`·`defer-large`·`normal` 등의 숫자) | 속도 조절 숫자 상한 | 해제 |
| 상수 3, 사용자 `max_slots`, OV170-187 설정 상한 | 숫자 상한 | 해제 |
| 전달 측정 상한 `relayed_max_slots`(기본 3) | 숫자 상한(OV170-244, 2026-12-22 변경) | 해제 |
| 길이 미상 상한 `unknown_pace_slots`(기본 2), 구조적 측정 불가 예외 상한 | 측정 신뢰 상한 | 유지 |
| 큰 작업과 어려운 작업의 보류(`hive.slot-task-too-large`, `hive.slot-task-deferred`) | 속도 조절 | 유지. 사용자가 진행하라고 하면 걸린 한도의 초기화까지 허용(OV170-334) |
| 측정된 모델별 한도의 `tight` | 모델 한도 | 유지. 사용자가 진행하라고 하면 그 한도의 초기화까지 허용(OV170-329) |

- 측정 신뢰 상한을 유지하는 이유: 측정이 늦거나 덜 정확하면 작업자가 많을 때 정지선을 넘은 뒤에야 알게 될 위험. 한도의 길이를 모르거나 구독 한도가 없는 계정이면 overclock을 켜도 그 상한까지
- 전달 측정 상한을 푸는 이유(유지관리자 결정 2026-12-22, OV170-244): Claude 데스크톱 앱에는 전달 측정뿐이라 overclock을 켜도 작업자가 2명으로 평소보다 적은 문제. 같은 결정으로 평소 기본값도 2에서 3으로 변경. 전달 값이 있으면 정지선 확인은 그대로. 남는 위험: 전달 값이 틀리면 정지선을 늦게 알 가능성
- 정지선은 작업자를 띄우기 직전마다 다시 검사하므로, 속도 조절을 풀어도 정지선에 닿는 순간 새 작업자 0개와 overclock 끝
- 속도 조절 해제가 overclock의 위험 그 자체. 켤 때 안내 문구의 "사용량이 빨리 줄어듦"이 이 뜻

- 2·3에서 거부되면 4에서 overclock도 끝(이유 `disk-floor`·`usage-stop`). 한도가 없는 계정과 다시 확인하라는 거부만 예외. 같은 잠금 안이라 거부와 끝 기록이 함께 저장
- overclock이 꺼져 상한이 줄어도 이미 띄운 작업자는 그대로. 새 예약만 상한 아래로 내려올 때까지 거부
- 거부 코드는 OV170-187의 상한 초과 코드를 그대로 쓰고, overclock이 방금 끝났으면 JSON에 `overclock.ended_reason` 추가. 사람용 출력에는 "overclock이 끝나 상한 N으로 돌아옴(이유: …)" 한 줄

## 상태 파일

### 위치와 분류

- 정본: 주 checkout의 `.hive/runtime/orchestrator/overclock.json`. 자리 기록과 같은 폴더, 같은 잠금. 다른 worktree에서 부른 `hive overclock`도 주 checkout의 이 파일을 읽고 씀(자리 기록과 같은 규칙)
- 기록: `.hive/runtime/orchestrator/overclock-history/<시작 시각>-<ID>.json`. overclock 한 번에 파일 1개(시작 때 만들고 끝날 때 끝 칸을 채움)
- Git 저장소가 아닌 프로젝트: 쓰는 작업자가 1개뿐이라(설계 "자리 기록") overclock이 의미 없음. `on`은 거부(`hive.overclock-not-available`)

OV170-088 상태 분류표(`crates/hive-core/src/state_registry.rs`)에 두 줄 추가:

| 경로 | 분류 | 다시 만들기 | 자동 정리 | 보고 이름 |
| --- | --- | --- | --- | --- |
| `.hive/runtime/orchestrator/overclock.json` | 파생 | `StartEmpty` | `Keep` | `overclock switch` |
| `.hive/runtime/orchestrator/overclock-history/` | 파생 | `StartEmpty` | `RetainDays(90)` | `overclock history` |

- `StartEmpty`가 안전한 이유: 파일이 망가져 격리되면 "빈 상태 = 꺼짐". 상태가 맞지 않을 때 기본값이 제한 풀림이 아닌 제한 있음
- 기록은 사용자 자료가 아님(Hive 동작 기록). 90일 뒤 Hades 정리. 스키마 버전 칸은 `schema_version: 1`로 쓰되 분류상 `NotTracked`(파생)
- `scripts/check-state-registry.py`가 새 경로 상수를 분류표와 대조하므로 등록 없이 구현하면 검사 실패

### 형식

```json
{
  "schema_version": 1,
  "id": "oc-20261217T0930Z-3f9a",
  "state": "on",
  "started_at": "2026-12-17T09:30:00Z",
  "expires_at": "2026-12-17T13:30:00Z",
  "limit_seconds": 14400,
  "task_id": "OV170-158",
  "generation": 4,
  "lease": {
    "renewed_at": "2026-12-17T09:40:00Z",
    "expires_at": "2026-12-17T10:10:00Z"
  },
  "started_by": "user",
  "setting_cap": 3
}
```

- 시각은 모두 Hive 시계의 UTC. 장치 번호·inode 같은 휘발성 값 저장 없음(OV170-088 3.3)
- `task_id`가 없으면 생략. `started_by`는 `user`(Skill이나 사용자가 직접 부름)만 허용. 에이전트가 스스로 켜는 경로 없음("Skill 문구" 참조)
- 끝나면 `overclock.json` 삭제(꺼진 상태 = 파일 없음)와 기록 파일의 끝 칸 작성

기록 파일:

```json
{
  "schema_version": 1,
  "id": "oc-20261217T0930Z-3f9a",
  "started_at": "2026-12-17T09:30:00Z",
  "limit_seconds": 14400,
  "task_id": "OV170-158",
  "generation": 4,
  "end_conditions": ["task-done", "user-off", "disk-floor", "usage-stop", "time-limit", "lease-expired", "generation-changed"],
  "ended_at": "2026-12-17T11:02:41Z",
  "end_reason": "task-done",
  "end_detail": "done/OV170-158.md recorded",
  "peak_workers": 7
}
```

### 끝 이유 코드

| 코드 | 언제 | 판정 방법 |
| --- | --- | --- |
| `task-done` | `--task`로 준 작업의 완료 | 자리 기록의 `done/<작업 ID>.md` 또는 `done/index.md`에 그 ID 존재. 자율 루프 ID면 `hive loop status`의 완료 |
| `user-off` | 사용자가 끔 | `hive overclock off` |
| `disk-floor` | 디스크 여유 공간이 전체의 10% 아래 | OV170-188 측정 함수. 측정 실패도 끝(측정 실패 때 새 자동 작업 보류라는 OV170-188 규칙과 같은 방향) |
| `usage-stop` | 사용량 모니터가 보류 | 자동 실행 허가 검사(OV170-172)가 정지·거부. 0자리 상태와 주간 하한 모두 해당. 사용량을 모른다는 거부는 제외(OV170-311) |
| `time-limit` | 시간 제한 경과 | 지금 ≥ `expires_at` |
| `lease-expired` | 지휘 세션이 임대 갱신을 멈춤 | 지금 ≥ `lease.expires_at` |
| `generation-changed` | 지휘 세션 교체(넘겨받기) | 현재 세대 ≠ `generation`. 새 지휘자에게 overclock 승계 없음 |
| `clock-changed` | 시계가 뒤로 감 | 지금 + 30초 < `started_at` 또는 지금 + 30초 < `lease.renewed_at`. 30초 안의 뒤로 가기는 시간 맞춤으로 보고 계속(OV170-311) |
| `state-damaged` | 파일 읽기 실패 | OV170-088 격리 뒤 기록 파일에 기재(기록 파일도 없으면 격리 보고만) |

- `task-done`의 "목표"는 `--task`가 없을 때 지휘 세대 하나. 지휘가 끝나면(넘겨받기·자리 기록 종료) `generation-changed`로 끝. 그래서 `--task` 없이 켜도 "그 지휘가 끝나면 끝"
- 평가는 게으른 방식: 상주 감시 프로세스 없이 `hive overclock status`·`on`·`renew`, `hive session slot` 명령, `hive loop` 새 반복 때마다 위 표를 검사. 처음 조건을 본 명령이 끝을 기록. 이 설계가 따르는 원칙: 현황판만을 위한 상주 프로세스 금지(orchestrator 설계 "Discord 현황판")
- 끝 시각: 기록의 `ended_at`은 끝을 발견한 시각. `time-limit`·`lease-expired`는 실제 기한도 `end_detail`에 적음(발견이 늦어도 기한이 지나면 새 작업자는 이미 거부되므로 안전상 차이 없음)

## 임대 갱신

목적: 지휘 세션이 죽거나 멈췄는데 overclock이 남아 다음 지휘자나 엉뚱한 루프가 제한 없이 작업자를 띄우는 일 방지.

- 임대 길이 30분, 갱신 간격 10분 이하 권장
- 갱신 방법 두 가지
  1. 자동: 같은 세대의 `hive session slot` 명령(`status` 제외)이 성공하면 임대를 지금부터 30분으로 늘림. 지휘 세션은 작업자를 띄우고 거두면서 이 명령을 자주 부르므로 따로 할 일이 거의 없음
  2. 직접: `hive overclock renew`. 지휘 세션이 CI를 기다리며 쉬는 동안 깨어날 때마다 호출
- 30분을 고른 이유: OV170-196의 깨우기 규칙은 CI를 기다리는 세션에 길게는 20분 간격의 대비 깨우기를 둠. 한 번 깨어날 시간 20분에 여유 10분. 10분 간격 권장은 한 번 놓쳐도 끊기지 않게 하는 여유
- 갱신은 같은 세대만. 세대가 다르면 거부(`hive.overclock-lease-stale`)와 함께 overclock 끝(`generation-changed`)
- 갱신으로 시간 제한(`expires_at`) 연장 불가. 임대 기한의 상한은 `expires_at`
- 임대가 끝나 overclock이 꺼진 뒤 다시 켜는 주체는 사용자(`on` 재호출)뿐. 지휘 세션의 재시작 경로 없음

## CLI

### 명령

```text
hive overclock on [--for <기간>] [--task <작업 ID>] [--output json]
hive overclock off [--output json]
hive overclock status [--output json]
hive overclock renew [--output json]
```

- `--for`: `<숫자>m` 또는 `<숫자>h`. 기본 `4h`, 최소 `10m`, 최대 `24h`. 범위 밖은 `hive.overclock-duration-invalid`로 거부(조용한 잘라내기 금지)
- `--task`: 계획 항목 ID(예: `OV170-158`) 또는 자율 루프 ID. 자리 기록·루프 기록에 없는 ID는 거부(`hive.overclock-task-unknown`). 완료된 ID도 거부
- `on`이 거부되는 경우(변경 0건): 이미 켜짐(`hive.overclock-already-on`, 바꾸려면 끈 뒤 다시 켬. 그래야 켤 때마다 조건 안내가 다시 나옴), 지휘 세대 없음(`hive.overclock-no-orchestrator`, 다음 행동: 지휘 시작), 디스크 기준 미달(`hive.overclock-blocked-disk`), 한도나 기준 도달(`hive.overclock-blocked-usage`, 사용량을 모르는 경우는 제외), Git 저장소 아님(`hive.overclock-not-available`)
- `off`: 상태 검증 없이 동작(OV170-088 3.4 탈출구). 꺼져 있으면 종료 0과 "이미 꺼짐". 망가진 파일도 백업 뒤 지움
- `status`: 읽기 전용이지만 끝 조건을 평가하고, 맞으면 끝을 기록(다른 명령과 같은 규칙). 출력: 켜진 상태·꺼진 상태, 남은 시간, 임대 기한, 작업 ID, 지금 작업자 수, 지금의 실제 상한, 최근 끝 이유
- `renew`: 꺼져 있으면 종료 0이 아닌 `hive.overclock-off`(지휘 세션이 끝난 것을 알아채게)
- 도움말 스냅샷과 `cli_help.rs` 등록

### 사람용 출력(한국어)

`on`:

```text
overclock 켜진 상태: 작업자 수 제한(설정 3개) 잠시 해제.
  끝나는 때(하나라도 먼저 오면 끝):
  - 시간 제한: 4시간 뒤(2026-12-17 22:30, 이 컴퓨터 시각)
  - 작업 완료: OV170-158
  - 사용자가 끌 때: hive overclock off
  - 디스크 여유 공간이 전체의 10% 아래로 내려갈 때(지금 31%)
  - 사용량 모니터의 정지 판정(속도 조절 숫자는 풀리지만 정지선은 그대로. 지금 상태: 평소)
  - 지휘 세션이 30분 동안 살아 있다는 신호를 보내지 않을 때
  - 지휘 세션이 바뀔 때
  끝나도 이미 일하는 작업자는 계속 진행, 새 작업자만 다시 3개까지.
  기록: .hive/runtime/orchestrator/overclock-history/20261217T0930Z-3f9a.json
```

`--task`가 없으면 "작업 완료" 줄 대신 "지휘가 끝날 때".

`off`·자동 끝:

```text
overclock 꺼짐(이유: 시간 제한 4시간 지남). 사용 시간 4시간 0분, 가장 많을 때 작업자 7개.
  새 작업자 상한은 다시 3개. 지금 7개가 일하는 중이라 3개 아래로 줄 때까지 새 작업자 0개.
```

`status`(꺼짐):

```text
overclock 꺼진 상태. 작업자 상한 3개(설정값).
  마지막 사용: 2026-12-17 13:30–17:30, 끝난 이유: 시간 제한.
```

### 사람용 출력(영어)

```text
Overclock on: the worker limit (setting: 3) is lifted for now.
  It ends at the first of:
  - time limit: in 4 hours (2026-12-17 22:30 local time)
  - task done: OV170-158
  - you turn it off: hive overclock off
  - free disk space falls below 10% of the drive (now 31%)
  - the usage monitor says stop (its pacing slot count is lifted, its stop line is not; now: normal)
  - the orchestrator sends no keep-alive for 30 minutes
  - another orchestrator takes over
  Running workers are not stopped when it ends; new workers go back to the limit of 3.
  Record: .hive/runtime/orchestrator/overclock-history/20261217T0930Z-3f9a.json
```

```text
Overclock off (reason: 4-hour time limit passed). Ran 4h 0m, peak 7 workers.
  New workers are limited to 3 again. 7 are running, so no new worker starts until fewer than 3 remain.
```

- 이유 문구 표: `task-done` 작업 완료 / task done, `user-off` 사용자의 끄기 / turned off by you, `disk-floor` 디스크 여유 공간 부족 / low free disk space, `usage-stop` 사용량 모니터 정지 / usage monitor stop, `time-limit` 시간 제한 경과 / time limit passed, `lease-expired` 지휘 세션 신호 끊김 / orchestrator stopped renewing, `generation-changed` 지휘 세션 교체 / orchestrator changed, `clock-changed` 컴퓨터 시계 역행 / clock moved back, `state-damaged` 기록 파일 손상 / record damaged
- 언어는 기존 사람용 출력 규칙(`human_output`의 언어 선택) 그대로. 번역 시험 대상

### JSON 출력

기존 CLI JSON 봉투(`schema_version`, `command`, `status`, `code`, `data`, `next_action`)를 그대로 쓰고 `data`만 정의:

```json
{
  "overclock": {
    "state": "on",
    "id": "oc-20261217T0930Z-3f9a",
    "started_at": "2026-12-17T09:30:00Z",
    "expires_at": "2026-12-17T13:30:00Z",
    "limit_seconds": 14400,
    "task_id": "OV170-158",
    "generation": 4,
    "lease_expires_at": "2026-12-17T10:00:00Z",
    "lease_renew_every_seconds": 600,
    "end_conditions": ["task-done", "user-off", "disk-floor", "usage-stop", "time-limit", "lease-expired", "generation-changed"],
    "ended_at": null,
    "end_reason": null,
    "history_path": ".hive/runtime/orchestrator/overclock-history/20261217T0930Z-3f9a.json"
  },
  "workers": {
    "running": 4,
    "setting_cap": 3,
    "effective_cap": null,
    "usage_monitor_state": "normal",
    "usage_monitor_slots": 3,
    "measurement_cap": null,
    "disk_free_percent": 31.0
  }
}
```

- `effective_cap: null`은 "숫자 제한 없음". `usage_monitor_slots`는 overclock이 없을 때의 `auto` 허용 자리(참고 값), `measurement_cap`은 유지되는 측정 신뢰 상한(없으면 null). overclock 켜진 상태의 `effective_cap` = `measurement_cap`
- 코드: `hive.overclock-on`, `hive.overclock-off`(끈 결과와 꺼진 상태 모두), `hive.overclock-ended`(자동 끝을 이번 명령이 발견), 위 거부 코드들
- `end_conditions`는 켤 때마다 출력의 일부라 Skill이 사람에게 그대로 전달 가능

## Skill

### 위치

orchestrator Skill(OV170-158)과 같은 배치:

- `harness/skills/overclock/`(정본), `harness/plugins/aigent-hive/skills/overclock/`, `harness/template/.agents/skills/overclock/`, `harness/template/.claude/skills/overclock/`
- `.claude` 본보기 폴더는 `SKILL.md`만, 나머지 셋은 `SKILL.md`와 Codex용 `agents/openai.yaml`. `references/` 없음(짧아서 필요 없음)
- Antigravity는 orchestrator 설계 결정대로 자동 작업자를 띄우지 않으므로(OV170-160 확인 전) Skill을 불러도 `on`이 의미 없음. Skill 본문에 그 한 줄
- 목록·묶음·스키마·Rust 투영·시험 고정 자료는 orchestrator 설계의 "제품 Skill 변경 목록"과 같은 파일들. 소비자 Skill 수는 그때의 수 + 1. 묶음: orchestrator와 같은 묶음, `skill_dependencies`에 `orchestrator`

### SKILL.md 본문(정본, 사본 4곳 바이트 동일)

```markdown
---
name: overclock
description: (overclock) Temporarily lift the orchestrator worker limit with `hive overclock`. Use only when the user explicitly asks for overclock in the current message; never infer it from urgency, speed, or a large backlog.
---

# Overclock

Overclock lifts the orchestrator's worker limit for a limited time. It never lifts the usage monitor or the disk floor. It is risky: more workers spend usage and disk faster.

## Workflow

1. Start only when the user explicitly asked for overclock in the current message. Never turn it on yourself, never renew an ended one, and never treat "hurry" or "keep going" as a request.
2. Run `hive overclock --help`. If unavailable, report the release unsupported; never edit the state file.
3. On: `hive overclock on --output json`, adding `--for <duration>` only when the user gave one (default 4h, max 24h) and `--task <id>` when the user named the task or goal. Do not raise the duration on your own.
4. After `on`, tell the user every entry of `data.overclock.end_conditions` in plain words, the time limit, the current usage-monitor state, any `data.workers.measurement_cap` that still limits workers, and that running workers keep going when it ends.
5. If `on` is refused, report the exact code and `next_action`. Never retry with other options to get around a refusal.
6. Off: `hive overclock off`. Status: `hive overclock status`. Report the end reason when it has ended.
7. While orchestrating with overclock on, run `hive overclock renew` at least every 10 minutes, including each wake-up while waiting for CI. If it returns `hive.overclock-off`, go back to the setting limit and tell the user why it ended.

## Boundaries

- Overclock lifts only count limits: the setting limit and the usage monitor's pacing slot count. Usage monitor stops, measurement-trust limits, the disk floor, model limits, and the one-orchestrator rule still apply.
- Antigravity does not start automatic workers yet, so overclock has no effect there.
- Discord and reports carry only the state, times, counts, and end reason.
```

- 이유 문장(ORC-18 원칙): "에이전트가 스스로 켜지 않음"의 이유는 위험 기능이라 사용자의 명시 결정이 필요하기 때문. 본문 첫 단락 "It is risky…"가 그 이유
- `agents/openai.yaml`:

```yaml
interface:
  display_name: "Overclock workers"
  short_description: "(overclock) Temporarily lift the orchestrator worker limit when the user asks."
  default_prompt: "Use $aigent-hive:overclock to turn overclock on, off, or show its status."
policy:
  allow_implicit_invocation: false
```

- `allow_implicit_invocation: false`: Codex가 문맥만 보고 스스로 부르지 않게 함. Claude 쪽은 `description`의 "explicitly asks" 문장이 같은 역할
- 경로 동작 고정 자료(`tests/fixtures/skills/routes/`) 2건: "overclock 켜 줘" → overclock Skill, "빨리 끝내 줘" → overclock Skill 아님

### orchestrator Skill에 더할 문장(OV170-158 본문, 사본 4곳)

- "Never run `hive overclock on`; only the overclock Skill does, at the user's explicit request. While it is on, renew the lease as the overclock Skill says." 한 문장. 소스 Skill `.agents/skills/orchestrator/SKILL.md`에도 같은 뜻
- 이 문장은 OV170-158의 본문 길이 한도 안에서 배치. 한도를 넘으면 overclock Skill 쪽 7번만 두고 orchestrator 쪽은 "overclock: see the overclock Skill" 한 줄

## 시험

`crates/hive-cli/tests/`(새 파일 `overclock.rs`)와 `crates/hive-core` 단위 시험. 시계·디스크 측정·사용량 판정은 가짜 값 주입:

| 번호 | 시험 | 기대 |
| --- | --- | --- |
| OC-1 | 설정 상한 3, overclock 꺼진 상태, 4번째 예약 | 거부(OV170-187 코드) |
| OC-2 | overclock 켬, 지역 측정 `normal`(허용 3), 설정 상한 3, 4·5·6번째 예약 | 모두 성공(숫자 상한 해제) |
| OC-2a | overclock 켬, `small-only`(허용 1), 2번째 예약 | 성공(속도 조절 숫자 해제) |
| OC-2b | overclock 켬, 길이 미상 한도(`unknown_pace_slots` 2), 3번째 예약 | 거부(측정 신뢰 상한 유지), overclock은 계속 |
| OC-2f | overclock 켬, 120초 안의 전달 측정만 있음, 3·4·5번째 예약 | 모두 성공(OV170-244). 끈 뒤에는 다시 거부 |
| OC-2g | 오래된 전달 측정만 있거나 측정 없음, 4번째 예약까지 | 모두 성공, "사용량 미확인 상태" 표시(OV170-329) |
| OC-2c | overclock 켬, `wait-reset`(허용 0) | 거부, `usage-stop` |
| OC-3 | 켬 → 시간 제한 지난 시계 → 예약 | 거부, 끝 기록 `time-limit`, `overclock.json` 없음 |
| OC-4 | 임대 30분 지난 시계 → `status` | 꺼진 상태, `lease-expired` |
| OC-5 | 같은 세대의 `slot update` 뒤 25분 → 예약 | 성공(자동 갱신) |
| OC-6 | `renew`의 임대 기한 상한 | 임대 기한 = `expires_at` |
| OC-7 | 넘겨받기로 세대 +1 → 예약 | 거부, `generation-changed`, 새 지휘자의 `renew`는 `hive.overclock-off` |
| OC-8 | `--task` 작업의 `done/` 기록 생김 → 예약 | 거부, `task-done` |
| OC-9 | 디스크 가짜 측정 9% → 예약 | 거부(OV170-188 코드), `disk-floor` |
| OC-10 | 디스크 측정 실패 | 거부, `disk-floor`(측정 실패 내용은 `end_detail`) |
| OC-11 | 사용량 모니터의 자동 작업 보류(0자리 상태, 주간 하한 각 1건) | 거부, `usage-stop` |
| OC-12 | 끝난 뒤 실행 중 작업자 7개 | 작업자 정지 0건, 새 예약은 3개 아래까지 거부 |
| OC-13 | `--for 25h`, `--for 5m`, `--for abc` | `hive.overclock-duration-invalid`, 변경 0건 |
| OC-14 | 이미 켜짐에서 `on` | `hive.overclock-already-on`, 변경 0건 |
| OC-15 | 디스크·사용량 정지 중 `on` | 각 거부 코드, 파일 생성 0건 |
| OC-16 | 망가진 `overclock.json` | 격리·백업, 꺼짐으로 처리, `off` 종료 0 |
| OC-17 | 시계가 `started_at`보다 1분 앞으로 감 | `clock-changed` |
| OC-18 | `on` 출력 | 사람용 한국어·영어에 끝 조건 7줄 전부, JSON `end_conditions` 7개 |
| OC-19 | 기록 파일 | 시작·끝 시각, 이유, 최대 작업자 수 기록. 91일 지난 기록은 Hades 정리 대상 |
| OC-20 | Git 저장소 아닌 폴더에서 `on` | `hive.overclock-not-available` |
| OC-21 | 다른 worktree에서 `on`, 주 checkout에서 `status` | 같은 상태(주 checkout 정본) |
| OC-25 | overclock 켬, 측정 없음 → 예약, 이어서 새 측정 → 예약 4건 | 첫 예약만 거부, overclock 계속, 4건 성공 |
| OC-26 | 거부 코드별 끝 판정 | 사용량 미확인·재확인 5종만 계속, 나머지는 종료 |
| OC-27 | 갱신 2초 뒤로 간 시계 → `renew` | 계속, 기록된 시각 유지 |
| OC-28 | 측정 없이 `on` → 한도에 닿은 측정 → 예약 | 켜짐과 사용량 미확인 표시, 예약에서 `usage-stop` |
| OC-22 | 상태 분류표 | `check-state-registry.py` 통과, 분류표 실행 대조 시험 통과 |
| OC-23 | 도움말·번역 | 도움말 스냅샷, 사람용 출력 번역 시험 |
| OC-24 | Skill | 사본 4곳 바이트 동일, 본문 길이 한도, 경로 동작 고정 자료 2건, 소비자 Skill 수 |

실제 동작 확인(OV170-174에 한 줄 추가): 지역 측정이 되는 터미널 Claude Code에서 overclock을 켜고 상한 3을 넘는 4번째 작업자가 뜨는 것, `off` 뒤 새 작업자가 거부되는 것, 실제 끝 기록 1건. 데스크톱 앱 Code 탭에서는 전달 측정 상한(기본 2)이 유지되는 것 1건. 증명 범위는 Claude Code만(orchestrator 실제 동작 시험과 같은 범위).

## 사용자 문서(쉬운 한국어)

넣을 곳: `docs/guides/`의 orchestrator 사용 안내(OV170-158이 만드는 안내, 없으면 `docs/skills.md`의 overclock 줄 아래 절), `README.md`·`docs/readme/README.ko.md`의 orchestrator 설명 한 줄, 웹사이트 해당 페이지. 본문 초안:

```markdown
## overclock: 잠깐 작업자 더 띄우기

평소 지휘 세션이 띄우는 작업자는 설정에서 고른 수(기본 3개)까지.
급한 일이 많을 때 overclock을 켜면 이 숫자 제한이 잠시 해제.

켜는 법: 에이전트에게 "overclock 켜 줘" 요청, 또는 직접 실행.

    hive overclock on            # 4시간 동안
    hive overclock on --for 8h   # 8시간 동안(최대 24시간)
    hive overclock off           # 바로 끄기
    hive overclock status        # 지금 상태

조심할 점: 작업자가 많을수록 사용량과 디스크 공간이 빨리 감소.
그래서 overclock은 아래 가운데 하나라도 먼저 오면 자동 종료.

- 정한 시간이 지났을 때(기본 4시간)
- 맡긴 일이 끝났을 때
- 사용자가 껐을 때
- 디스크 여유 공간이 전체의 10% 아래로 내려갔을 때
- 사용량 모니터가 멈추라고 했을 때
- 지휘 세션이 30분 동안 "아직 일하는 중" 신호를 보내지 않았을 때
- 다른 지휘 세션이 일을 넘겨받았을 때

overclock이 켜져 있어도 사용량 모니터의 "멈춤"과 디스크 보호는 그대로 적용. 풀리는 것은 작업자 수의 숫자 제한뿐.
끝나도 이미 일하는 작업자는 계속 진행, 새 작업자만 다시 원래 수까지.
켜고 끈 시각과 꺼진 이유의 기록 위치: `.hive/runtime/orchestrator/overclock-history/`.
에이전트가 overclock을 켜는 경우는 사용자가 먼저 요청했을 때뿐.
```

## 하지 않는 것

- 사용량 모니터·디스크 기준·모델 상한·"저장소당 지휘자 1명"을 넘는 방법
- 사용자 전역 기본값으로 늘 켜 두기, 설정 파일에 저장(켤 때마다 명시 결정)
- 끝난 overclock의 자동 재시작
- 상주 감시 프로세스
- 실행 중 작업자 정지

## 결정 기록

구현 PR이 `docs/decisions/`에 "overclock 방식" 기록을 추가(위 결정 4건과 임대 30분·갱신 10분의 이유). OV170-188의 디스크 기준 결정 기록과 서로 연결.
