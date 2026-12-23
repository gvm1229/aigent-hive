# 설치본 usage guard의 source 적용

Source 개발도 설치된 `hive usage`를 단일 정본으로 사용. 별도 Python gate, 15초 watcher,
source-local threshold·halt state 없음.

## 사람이 읽는 결과

- 설정한 한국어·영어에 맞춘 짧은 결과와 다음 행동 표시
- 기준 변경 예: 30% → 10%의 이전·새 기준 표시
- 자동 도구·Skill·훅의 기계 판독에는 기존 `--output json` 유지, 사람용 명령에서는 생략

## 대상 분류

| 대상 | 사용량 보호 | Threshold |
| --- | --- | --- |
| `.hive/config/harness.toml` 보유 Hive project | 활성 | `max(global, project)` |
| `hive-source.json` 보유 Aigent Hive source | 활성 | global |
| 자체 `AGENTS.md`만 보유한 project | 비활성 | 없음 |
| 빈 folder | 비활성 | 없음 |

Non-Hive target의 `status`, `enforce`, threshold 변경, session override, halt marker와 runtime
file 생성 없음. Project threshold 요청의 global 변경 재해석 금지.

## Hive 기능과 guard 분리

Non-Hive의 guard 비활성은 Hive 전체 비활성과 별개. `quick-answer`, prompt 개선, user-root
지식처럼 project state가 불필요한 Skill은 setup·usage preflight 없이 사용. Project plan,
run, file ownership이 필요한 workflow만 한 번의 명확한 project 활성화 승인 대상으로 분리.
승인 뒤 capability 확인과 run bootstrap은 해당 workflow가 자동 처리하며 usage guard 오류로
내부 전제 노출 금지.

경고보다 신뢰성 우선: 같은 경고만 반복되는 상태 금지(사용자가 사용량 보호를 꺼 버리는 원인).
빠진 기능을 먼저 고치고, 고치기 전에는 경고 1회만 표시.

## Source task preflight

Source task 시작 시 active host의 정확한 session ID·process ID 사용:

```text
hive usage enforce --target <source-root> --host <active-host> --session-id <current-session-id> --process-id <current-process-id> --user-root <user-root> --output json
```

Task당 one-shot 확인 1회. Tool·mutation·push·최종 응답 전 반복 gate와 background watcher 없음.
Exit `3`, `hive.usage-limited`, `hive.usage-unknown`: guard control·동의한 fallback recovery 외
작업 중단.

## 0.15.3 호스트별 5시간·주간 보호

0.17.0 수정 3부터 설정 질문은 아래 "도구별·한도별 사용량 보호"로 바뀜. 이 절은 이미 저장된 `host_windows` 설정을 읽는 방식으로 계속 유효.

사용량 보호를 켜면 `hive setup --scope user --section usage`가 선택한 앱마다 한 번씩, 앱 순서대로 질문.
제목은 `[n/N] Claude Code · 5시간 한도 여부`처럼 앱 이름 표시.

1. 이 앱 구독에 5시간 한도가 있는지: 예/아니요
2. 예이면 보호할 한도: 1 5시간만(A) · 2 주간만(B) · 3 둘 다(C). 아니요이면 이 질문 없이 주간만
3. 잔여량 기준(0~99): A·B·주간만은 1개, C는 5시간·주간 기준을 각각 질문

Antigravity는 5시간·주간 구분 없이 사용량 묶음(provider pool)만 알려 주므로 잔여량 기준 1개만 질문.
저장은 `five_hour_limit: false`·`guard: weekly` 모양, 평가는 모든 묶음에 그 기준 적용. `--show`에는 `guard: provider`로 표시.

- 저장: `usage_guard.host_windows.<host>`. 앱 항목이 없는 이전 설정은 단일 기준의 기존 동작 유지(5시간 우선, 없으면 주간)
- 평가: 보호하기로 고른 한도만 각자의 기준으로 확인. 고르지 않은 한도의 소진·측정 없음은 차단 사유 아님. 0%·초기화 보호도 고른 한도에만 적용. 프로젝트별 기준은 각 한도의 하한을 올림
- 측정 없음: 고른 한도의 측정이 없으면 `hive.usage-unknown` 유지. 결과의 `missing_windows`와 문구가 빠진 한도를 표시하고 `next_action`이 세션 기록 설정·세션 해제·동의한 대체 조회를 안내
- 세션 해제 뒤: `hive usage session --action disable --confirm-session-disable` 뒤 같은 연결의 `enforce`: 측정이 없어도 `hive.usage-session-bypassed`(종료 코드 0), 새 차단 기록 없음. `status`와 자동 실행 직전 재확인도 같은 판단(같은 연결이 계속 해제 상태일 때만). 측정된 0%는 0% 보호의 별도 해제 전까지 차단
- 표시 기준: `enforce`·`status`의 `threshold_remaining_percent`는 고른 한도 기준 중 가장 높은 값, `guarded_windows`에 한도별 기준
- 실행 중 감시(Codex): 시작 전 검사와 같은 앱별 선택·한도별 기준 적용. 앱 항목이 없으면 단일 기준. `hive usage monitor status`와 `hive setup --scope user --show`의 `usage_windows`에 같은 선택 표시
- Codex 30일 한도: codex-cli 0.167의 43,200분 단일 창은 주간 자리의 긴 한도로 해석. 그 밖의 창 길이는 0.17.0부터 길이 미상 창으로 기록(아래 "Codex 길이 미상 한도")

## Quota Reset Guard

- `0.11.0` 개발 범위: `usage_guard.quota_reset_guard_enabled` 기본값 `true`
- 같은 세션·계정·사용량 묶음·집계 구간의 유효한 두 측정에서 잔량 증가 시 `hive.usage-reset` 자동 실행 차단
- 첫 측정: 비교 기준만 기록. 초기화 시각 예약·외부 소식 추적 제외
- 비교 시점: `enforce`의 새 측정. 진행 중 추론의 15초 감시·호스트 프로세스 중단은 미지원
- 제한 표시: `status`의 `quota_reset_guard_monitoring=false`. 공개 설치본의 지원 여부와 개발 구현 구분
- 0.12.1의 초기화 중단은 해당 요청 한 번만 적용. 다음 사용자 요청은 새 관측으로 재판정, 확인 명령·재개 잠금 없음

현재 작업의 초기화 감지만 제외하는 개발 명령:

```text
hive usage session --target <hive-target> --host <active-host> --session-id <current-session-id> --process-id <current-process-id> --user-root <user-root> --action disable-reset-guard --confirm-reset-guard-disable
```

- 복원: 확인 인자 없이 `--action enable-reset-guard`. 두 동작 뒤 같은 연결 정보로 `enforce` 필수
- 전역 설정·잔여량 하한 보호 유지. 낮거나 알 수 없는 잔여량의 차단 유지
- 초기화 표식은 과거 관측 기록, 새 요청의 사용량 하한·0% 확인 유지
- 다른 호스트·세션·프로세스에 제외 권한 이전 금지. 일반 보호의 켜기·끄기와 별개 설정
- 공개 설치본의 도움말에서 지원 여부 확인. 15초 감시·진행 중 작업 중단의 구현 증명과 구분

## Threshold 변경

기준은 항상 남은 비율. 각 호스트의 측정값을 먼저 남은 비율로 바꾼 뒤 비교: Claude는 사용한 비율을 보고하므로 제품 기본값인 남은 20% 기준은 Claude 80% 사용에서 멈춤, Codex·Antigravity는 남은 비율을 그대로 비교(남은 20%에서 멈춤).

명시적 global 변경:

```text
hive usage threshold --user-root <user-root> --remaining-percent <0..99>
```

설정 완료 Hive project의 조기 중지 변경:

```text
hive usage threshold --target <project-root> --remaining-percent <0..99>
```

0.15.3부터 global 변경은 기본 기준과 함께, 앱별 한도 선택이 저장된 모든 앱의 보호 한도 기준을 같은 값으로 변경.
결과의 `host_windows_updated`에 바뀐 앱 표시. 앱·한도마다 다른 기준은 `hive setup --scope user --section usage`로 설정.
0.15.2는 `host_windows`가 있는 `user-setup.yml`을 알 수 없는 항목으로 거부하므로 0.15.2로 되돌리기 전 해당 항목 제거 필요.

0.13.2의 허용 범위0~99%.0%는 비활성화가 아닌 소진 보호, 양수 할당량 실행과 크레딧 잔액에 무관한0% 차단. 더 높은 프로젝트 하한 유지.

Global `20%`, project `40%`: 적용값 `40%`. Non-Hive target의 project `40%` 요청: mutation
`0건`, 적용 threshold 없음.

## Session control

현재 binding만 비활성화:

```text
hive usage session --target <hive-target> --host <active-host> --session-id <current-session-id> --process-id <current-process-id> --user-root <user-root> --action disable --confirm-session-disable
```

재활성화:

```text
hive usage session --target <hive-target> --host <active-host> --session-id <current-session-id> --process-id <current-process-id> --user-root <user-root> --action enable
```

새 session 기본값: 활성. Raw account·session ID 저장 없음. Native sensor 우선, CodexBar는
별도 동의를 받은 failure-only fallback. Provider credential·API 호출·OMX/OMC·host process signal
경로 없음.

## 자동 재개와 반복 작업 준비

- `0.11.0` 자동 `run resume`: 현재 호스트의 `--session-id`, 양수 `--process-id`, 실행할 `--role` 필수. 수동 복구의 기존 읽기 전용 동작 유지
- `--user-root`에 연결된 사용자 루트를 전달하여 전역·프로젝트 정책 함께 적용. 계정 지문 생략은 센서가 계정 하나만 식별한 경우에 한정
- 자동 재개 내부의 공통 사용량 검사 1회. 같은 실행을 위한 선행 `usage enforce` 중복 호출 제외
- 허가 기록 직전 정책·세션 제어·중단 기록 지문 재확인. 이후 `loop` 준비와 결과 등록도 같은 결합 확인, 변경 시 거부
- 반복 작업의 사용량 근거에 `user_root`를 선택적으로 전달 가능. 전역 정책을 사용해 발급한 허가는 같은 사용자 루트로 검증 필수
- 새 허가 기록 형식 2와 기존 형식 1 판독 지원. 이미 발급한 같은 작업의 허가 재발급 금지
- 초기화 차단 뒤 정확한 중단 지문의 명시적 확인과 새 측정 필수. 실행 중 모델 중단·15초 감시는 이 명령의 보장 범위 밖

Windows Codex에서 명령·사용량 검사(`20260919T082740-2745afbd4d3d`, Git 이력)
66개 통과, POSIX 전용 4개 제외. [CLI 단위 시험](../../tests/results/runs/20260919T083543-4aa35fb79366.md)
462개 통과, 별도 실행 환경 1개 제외. 합성 입력의 명령 결과와 상태 보존 증거이며 실제 호스트 실행·다른 운영체제 증명 제외.

## 0.12.0 기본 활성 소진 보호

- 목적: 구독 잔여량 0%에서 Hive 경유 새 자동 작업 차단, 유료 크레딧으로의 자동 진행 위험 감소
- 기본 활성: 전역·현재 대화의 일반 보호 해제 뒤에도 검사 유지. 전달된 세션·주간·제공자 모음 중 하나라도 0%면 `hive.usage-quota-exhausted`, 종료 코드 3
- 누락·손상·만료·다른 계정: 안전한 판단 불가로 차단. 충분한 다른 창의 잔여량이나 유료 크레딧으로 소진 창 대체 금지
- 차단 기록과 새 측정: 기존 초기화 보호의 저장·원자적 교체 경로 재사용. 단순 재개·초기화 확인으로 소진 해제 불가
- 잔량 회복: 새 측정 뒤 소진 차단 해제 가능. 일반 초기화 보호 활성 시 증가 감지의 별도 확인 절차 유지
- 현재 대화 한정 제외: 정확한 호스트·대화·프로세스의 아래 별도 명령. 새 대화·프로세스 기본 활성

```text
hive usage session --target <hive-target> --host <active-host> --session-id <current-session-id> --process-id <current-process-id> --user-root <user-root> --action disable-zero-quota-guard --confirm-zero-quota-guard-disable
```

- 복원: 확인 인자 없는 `--action enable-zero-quota-guard`, 두 명령 뒤 같은 연결의 `enforce` 필수
- 제외 뒤 일반 하한 보호 유지. 두 보호를 각각 명시적으로 해제한 경우만 측정 우회·크레딧 사용 가능성
- Windows·Codex 개발 검증: Rust 사용량102개·공개 명령28개 통과, Windows 링크 시험1개 제외. 합성 측정·파일·제어 결합의 증명
- 실제 계정의 0% 소진·유료 전환 시험 미실행, 계정 비용 발생 시험 제외. 지원 중단 연결 없는 진행 중 호스트 호출·Hive 밖 호출의 크레딧 사용 방지 보장 제외
- 0.12.0 검증 당시 설치 0.11.1과 개발판 구분. 도움말의 새 명령 지원 확인 선행, 사용자 설치 승인 별도

## Windows 실행 중 세션 중단

- 공개0.13.0의 선택형 기능, 개발0.13.1에서 기존 하한·조회·갱신 보정. Windows 11 x64·Codex 26.1013.4894.0 범위, 다른 앱 버전·운영체제·원격·클라우드 미지원
- 실제로 잰 값이 선을 넘거나 초기화가 확인된 때만 감지 당시 작업에 한 번 중단 요청(0.17.0부터 Codex Desktop 중단을 켠 경우만). 사용량을 재지 못한 것과 감시기 오류로는 중단 없음(OV170-251). 같은 사건으로 사용자 재개·새 입력·앱 재시작 차단 없음
- 시작 간격 15초·조회 제한 5초·실패 재시도 2초. 연속 실패는 상태에 한 번 기록, 정상 조회 회복 후 다음 실패 구간 감지
- 앱 전체 종료·일시정지·호스트 프로세스 신호 없음. 현재 사용자·공식 패키지·생성 시각·보유 핸들 확인
- 앱 연결로 대화 소유·실행 상태 확인, 응답의 문장 저장 없음. 사건 때 중단 요청 우선·5초 확인, 제어 연결 재시작의 과거 요청 재전송 억제
- 사건은 원인·확인 결과의 기록. 보호 잠금·해제·확인 명령 없음, 사용자의 Codex 재개·새 메시지 허용. 이전 작업 자동 재개 없음
- 0.16.x까지의 [안내 창](../research/usage-stop-notice-0.12.1.md)은 0.17.0에서 제거. 아래 [0.17.0 Discord 사용량 보호 알림](#0170-discord-사용량-보호-알림) 참고
- 기존 하한·0% 보호 유지. 서버 처리·과금 종료 시각과 소비 상한 보장 제외

```text
hive usage monitor preview --user-root <user-root>
hive usage monitor enable --user-root <user-root> --confirm <preview-digest> --confirm-session-interruption
hive usage monitor status --user-root <user-root>
hive usage monitor disable --user-root <user-root>
```

- 설치 전 미리보기의 설정·상태·고정 실행 파일·로그인 예약 경로 확인. enable은 정확한 미리보기 지문과 버전별 설치 승인 필수
- status의 정상 관측·제어 연결·미확인 대화 부재와 마지막 중단 결과를 구분. 지난 사건의 존재는 새 실행 차단 조건에서 제외
- disable은 소유 예약만 제거, 사건과 고정 실행 파일 보존. 관리된 개발 설치 원복은 별도 백업 경로
- [공개0.13.0 수용](../research/public-test-0.13.0.md)·[이전 개발 설치 영수증](../../tests/results/session-stop-one-shot-installation-0.12.1.json). 개발판 수용과 현재 사용자 감시의 실제 정상 여부 구분

## 0.17.0 사용량 보호의 두 방식(OV170-165)

사용량 보호 방식은 `auto`(자동 조절)와 `hard-cap`(고정 하한) 둘. 새 설치의 기본은 `auto`([설계 결정 22–37](../plans/orchestrator-skill-design.md#사용량-보호의-auto-방식)).

| 방식 | 정하는 것 | 직접 시킨 일 | 자동으로 도는 일 |
| --- | --- | --- | --- |
| `auto` | 남은 양·초기화 시각으로 자동 작업의 자리 수(0–3)와 크기 | 한 줄 안내 뒤 계속 | 허용 자리 안에서만 시작. 0자리면 시작 0건 |
| `hard-cap` | 정한 남은 비율(기본 20%) 이하에서 정지 | 하한 이하에서 정지 | 하한 이하에서 정지 |

- 다섯 상태: `defer-large`(주간 한도가 시간보다 빨리 줄어듦, 1자리·작은 일만), `large-now`(5시간 한도 넉넉, 3자리), `wait-reset`(5시간 한도가 적고 30분 안에 초기화, 0자리·초기화 뒤 재개), `small-only`(5시간 한도 부족, 1–2자리), `normal`(긴 한도만 있음, 3자리)
- 주간 하한: 긴 한도(주간, Codex 30일 한도 포함)의 남은 5% 이하에서 자동 작업 시작 0건. 결과 코드 `hive.usage-auto-weekly-floor`. 소진(0%)은 `hive.usage-auto-exhausted`. 크레딧·추가 요금으로 하한 이동 0건
- 측정 없음: 방식을 고른 뒤에는 자동 작업 시작 0건(`hive.usage-unknown-automatic`, 빠진 한도·원인·해결 명령 표시), 직접 시킨 일은 경고 뒤 계속
- 프로젝트 기준: `auto`에서 프로젝트 기준(`hive usage threshold --target`)이 전역 기준보다 높으면 그 값이 그 프로젝트의 주간 하한이 됨(`weekly_floor_source: project`)
- 자동 작업 판정 위치: `hive usage enforce`와 `hive usage status`의 `data.auto`, 자동 실행 사전 확인(`hive run resume --dispatch-intent automatic` 등)의 거부. 자리 예약(OV170-157·166), [통합 허가 검사와 훅(OV170-172)](#0170-자동-실행-허가-검사ov170-172), 루프 재개(OV170-167), 모델별 한도(OV170-168)는 각 항목에서 이 답을 사용

기본값(`usage_guard.auto`, 도구별 `usage_guard.tools.<도구>.auto`로 덮어쓰기 가능):

| 키 | 기본 | 범위 | 뜻 |
| --- | --- | --- | --- |
| `pace_margin` | 0.10 | 0.00–0.50 | 남은 양과 남은 시간의 차이를 "빠듯"으로 보는 폭 |
| `large_task_floor` | 0.40 | 0.05–0.95 | 5시간 한도가 이 비율 이상이면 큰 작업 가능 |
| `reset_soon_minutes` | 30 | 1–120 | 이 시간 안의 초기화는 기다림 |
| `weekly_floor_percent` | 5 | 0–99 | 긴 한도의 자동 작업 하한 |
| `unknown_pace_slots` | 2 | 0–3 | 길이를 모르는 한도가 있을 때 자리 상한 |
| `max_slots` | 3 | 1–3 | 자리 상한 |

결과 모양(`hive usage enforce --output json`의 `data`):

```json
{
  "mode": "auto",
  "mode_source": "user",
  "auto": {
    "state": "small-only",
    "allowed_slots": 2,
    "task_size": "small",
    "tier_bias": "lower",
    "wait": null,
    "block": null,
    "applies_to": "automatic",
    "windows": [
      {"name": "session", "window_minutes": 300, "length": "5-hour", "cadence": "short", "left": 0.3, "time_left": 0.2, "pace": "spare", "resets_at_unix_seconds": 1765003600},
      {"name": "weekly", "window_minutes": 10080, "length": "weekly", "cadence": "long", "left": 0.8, "time_left": 0.6, "pace": "spare", "resets_at_unix_seconds": 1765362880, "floor": 0.05}
    ],
    "model_windows": [
      {"family": null, "model": null, "scope": "all-models", "pace": "unknown", "unreadable": "not-readable-here", "slot_cap": 2}
    ],
    "model_windows_readable": false,
    "effective": {"pace_margin": 0.1, "large_task_floor": 0.4, "reset_soon_minutes": 30, "weekly_floor_percent": 5, "weekly_floor_source": "default", "unknown_pace_slots": 2, "max_slots": 3},
    "measurement": {"trust": "local", "measured_at": 1765000000},
    "reason_code": "hive.usage-auto-small-only"
  },
  "auto_notice": "The 5-hour limit has only 30% left, so start with small work. It resets in about 1 hour, and work you asked for goes on as it is."
}
```

- 바꾸기: `hive usage-guard set [--tool <도구>] --mode auto|hard-cap`, 값 하나는 `hive usage-guard set [--tool <도구>] --auto weekly_floor_percent=10`. 범위 밖·모르는 키는 거부하고 파일은 그대로. 설정 질문은 `hive setup --scope user --section usage`
- 확인: `hive usage-guard status`가 도구마다 방식(자동 조절·고정 하한·방식 선택 대기)과 `auto`의 주간 하한 표시
- 0.17.0 전 설정: `usage_guard.mode`가 없는 설정은 저장된 하한 그대로 `hard-cap`(`mode_source: pending-question`). 측정 없음의 동작도 그대로. `hive update`는 터미널에서 방식을 한 번 묻고, 터미널이 아니면 `mode_question_pending: true` 표시만 추가. 정책 지문은 고르기 전까지 변경 0건
- 되돌리기: 0.17.0 전 판으로 내리기 전에 `usage_guard`의 `mode`·`auto`·`mode_question_pending`(도구별 `mode`·`auto` 포함) 키 삭제. 옛 판은 모르는 키가 있는 설정 거부
- 측정 분류 근거: 측정이 없을 때 `status`·경고 결과에 `measurement_class`(`no-measurement-target`·`invalid`·`temporary-failure`)와 근거 문장 `basis`. Codex API 키·Bedrock·GCP 계정과 Claude의 `not_applicable` 전달은 `no-measurement-target`
- 미확인: 실제 PC의 다섯 상태 관측(이 PC는 측정 없음 상태만 관측, 나머지는 고정 자료 시험으로 증명, [OV170-165 기록](../research/overhaul/OV170-165.md))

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
- 보이는 곳: `hive usage-guard status`(`tools[].recommendation`), `hive usage status`·`hive usage enforce`(`data.auto_notice`), 세션 시작 안내, Discord 하한 알림의 마지막 줄
- 세션 시작 안내의 반복: 도구마다 판정이 바뀐 때만 다시 표시. 기록 `.hive/runtime/usage-guard/tools/recommendations.json`
- 추천 없음: 측정값 없음, 15분이 지난 값, 초기화 시각 미상 또는 경과, 있어야 할 한도의 값 누락

### 마무리 알림(OV170-258)

한도를 다 쓰기 전에 Hive가 AI 에이전트에게 작업을 줄이고 마무리해 달라고 부탁하는 글. 앱의 공식 훅으로 글만 전달하며 도구와 요청은 그대로 동작. **부탁이며 보장이 아님.** AI 에이전트가 따르지 않을 수 있고, 실제 앱에서의 효과는 세 앱 모두 아직 미확인.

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
- 앱: 지금은 Claude Code만. Codex와 Antigravity는 훅 등록 전이라 전달 0건
- 바꾸기: `hive setup --scope user --section usage`. 저장 위치 `usage_guard.wrap_up_reminder`(`early_enabled`, `paid_enabled`, `slow_down_remaining_percent`, `wrap_up_remaining_percent`, `apps`)
- 끄기: 설정 질문, 또는 환경 변수 `HIVE_WRAP_UP_REMINDER=off`. 사용량 모니터 전체를 끄면 함께 중단
- 확인: `hive usage-guard status`와 `hive usage monitor status`의 마무리 알림 줄

### 모델별 한도의 판정(OV170-168)

일부 요금제는 계정 전체 한도 말고 특정 모델만의 한도도 둠. `auto`는 그 한도를 모델 계열마다 판정해 자동 작업의 단계(모델) 선택과 자리 예약에 씀. 직접 시킨 일에는 적용 없음.

- 읽는 곳: 데스크톱 앱의 전달 값(`hive usage relay`)에 든 `Weekly · <모델>` 한도, Codex 답의 한도별 묶음(아래 "Codex 모델별 한도"). 터미널 Claude(상태 줄만 있음)는 읽기 불가
- 결과 위치: `data.auto.model_windows`(항목마다 `family`·`model`·`limit_id`·`pace`·`windows`), 읽을 수 있는 환경인지는 `data.auto.model_windows_readable`
- 모델 계열(`family`): Claude는 모델 이름의 첫 단어(`claude-opus-5-5`·`opus`·`Weekly · Opus` 모두 `opus`), Codex는 모델 이름 전체(소문자). `hive roster models` 답의 `model_family`와 같은 값이라 둘을 이어 읽으면 됨
- 속도 판정(`pace`): 계정 한도와 같은 계산(`pace_margin`). 판정에 따른 자리 예약(`hive session slot claim --model`) 동작:

| `pace` | 뜻 | 자리 예약 |
| --- | --- | --- |
| `spare`·`on-pace` | 여유·적정 | 모델별 상한 없음 |
| `tight` | 이 속도면 초기화 전에 바닥(남은 0% 포함) | 그 모델의 새 예약 거부(`hive.slot-model-limit`). 작업을 미루거나 허용된 다음 단계의 모델로 예약 |
| `unknown` | 읽지 못함(터미널 Claude, 읽지 못한 묶음, 길이 미상, 지난 초기화 시각) | 그 모델 계열의 자리 `unknown_pace_slots`(기본 2)개까지 |

- 터미널 Claude: `model_windows`에 모든 모델을 덮는 `unknown` 항목 하나(`scope: all-models`, `unreadable: not-readable-here`). "넉넉"으로 보는 경로 없음
- 읽을 수 있는 환경에서 자기 한도가 없는 모델: 모델별 상한 없음(계정 한도의 판정만 적용). Codex 답에 한도별 묶음이 없을 때도 동일
- 거부 문장 끝에 `auto` 상태·이유·다음 초기화 시각 한 줄. 보호할 모델을 사용자가 고르는 선택지는 0.17.0에 없음
- `hard-cap`과 방식 선택 대기: `auto` 묶음이 없어 모델별 판정 미적용(고정 3자리)
- 미확인: 실제 계정의 Codex 한도별 묶음 모양(OV170-185), 데스크톱 전달 값의 판정은 고정 자료 시험으로만 증명

## 0.17.0 자동 실행 허가 검사(OV170-172)

사람이 직접 시키지 않았는데 사용량을 쓰는 일(자동 작업)은 모두 검사 하나를 거침. 검사의 답 없이 자동 작업 시작 0건([설계 "자동 실행 허가 검사"](../plans/orchestrator-skill-design.md#자동-실행-허가-검사7차-ov170-172)).

- 쉬운 설명: 놀이기구 표와 비슷. 표(허가)는 한 사람(세션·프로세스), 한 놀이기구(작업 종류·작업 ID)에 한 번만 쓸 수 있고 60초가 지나거나 규칙(정책)이 바뀌면 못 씀. 직접 시킨 일의 통과와 그 일에서 넘겨주는 다음 일(위임)의 표는 별개
- 명령: `hive usage authorize --kind <종류> --task-id <ID> --target <폴더> --session-id <ID> --process-id <PID>`가 표를 주고(`hive.usage-automatic-authorized`, `data.permit`), 시작 직전에 `hive usage authorize consume --permit <ID> ...`가 표를 씀(`hive.usage-permit-consumed`). 표는 `.hive/runtime/usage-permits/`에 저장, 쓴 표·만료 뒤 12시간 지난 표는 새 표를 줄 때 정리
- 작업 종류: `slot`(작업자 자리), `retry`(재시도), `advisor`(검토자·읽기 전용 에이전트), `loop-iteration`(루프 시작·반복·재개), `run-resume`(`hive run resume`), `lane`(`hive msg` 중개 작업자, `hive msg flow`의 단계), `scheduled`(예약으로 깨어난 실행), `subagent`(호스트가 띄우는 하위 에이전트·새 세션), `delegation`(직접 요청 뒤의 위임)
- 거부 코드: 측정 없음 `hive.usage-unknown-automatic`, Claude 세션에 쓸 수 있는 측정값 없음 `hive.usage-relay-required`, 다른 프로세스의 전달 값 `hive.usage-relay-session-mismatch`, `auto`의 0자리(`hive.usage-auto-wait-reset`·`hive.usage-auto-weekly-floor`·`hive.usage-auto-exhausted`), 표 문제 `hive.usage-permit-unknown`·`-used`·`-expired`·`-mismatch`·`-policy-changed`. 하한 정지·이전 정지 기록은 `enforce`의 원래 코드 그대로
- 관찰 경고: 방식을 고른 뒤에는 `hive.usage-observation-warning`이 자동 작업의 통과가 아님. 방식 선택 대기 중에는 0.17.0 전부터 있던 경로(`run-resume`·`loop-iteration`·`lane`)만 옛 동작(경고 뒤 계속), 새 경로는 거부
- 통과로 남는 것: 사용자가 고른 세션 해제(`hive.usage-session-bypassed`)와 보호 끔(`hive.usage-disabled`·`hive.usage-preflight-disabled`). 표의 `usage_code`에 기록
- 바뀐 호출부: `hive run resume`은 이 검사를 직접 부르고 실행 허가 기록(`dispatch-authorizations`)을 쓰기 직전에 표를 씀(기록의 `usage_permit_id`). 자율 루프의 준비는 그 실행 허가를 다시 확인. `hive msg flow start|advance|requeue`와 `hive msg ack`은 Hive 프로젝트에서 사용량 보호가 켜져 있으면 `--session-id`·`--process-id`가 필요하고, 없거나 거부되면 단계 메시지 생성 0건(`hive.msg-flow-usage-session-required` 또는 거부 코드). 거부된 `flow start`의 파일 쓰기 0건
- 도구별 훅(`auto`를 고른 뒤): 직접 도구 호출과 요청은 하한 아래여도 멈추지 않고 안내 한 줄(Claude `systemMessage`, Antigravity `PreToolUse`의 `reason`). 하위 에이전트·세션을 띄우는 Claude 도구(`Agent`·`Task`·`Workflow`·`mcp__ccd_session__start_session`·`mcp__ccd_session__hand_off_to_session`)만 판정(OV170-234, 유지관리자 결정 D2): 그 세션의 쓰지 않은 `subagent` 표가 있으면 그 표를 쓰고 통과. 그 밖의 정지 조건은 하나뿐: 실제로 잰 값이 사용자가 정한 선을 넘었고(`hive.usage-auto-weekly-floor`·`hive.usage-auto-exhausted`) 그 한도가 아직 초기화 전. 측정 없음·초기화가 지난 값·5시간 속도 조절만 걸린 경우는 통과와 한 줄 알림. 기록 나이는 따지지 않음(이유: 한 창 안의 사용량은 증가만 가능). `hive usage relay`로 넘긴 데스크톱 값도 사용자 루트의 도구별 기록(`.hive/runtime/usage-guard/tools/claude.json`)에도 저장, 훅의 판정 근거로 사용. `hive usage session --action disable`로 끈 세션은 모든 방식에서 통과. `hard-cap`과 방식 선택 대기 중에는 옛 훅 그대로
- 실행 중 감시(Windows Codex, `auto`를 고른 뒤): 최근 12시간 안에 자동 작업 표를 받은 세션만 중단 대상. 직접 작업 세션만 하한에 닿으면 중단 없이 알림 1건(`usage-threshold-notice`, `stop_method: notice-only`). `hard-cap`은 그대로
- 한계: 훅이 없는 호스트(Codex, 훅이 등록되지 않은 Antigravity)와 Antigravity의 하위 에이전트 도구(훅 문서에 이름 없음)는 Skill 문장과 이 검사 명령만으로 지킴. 호스트가 띄우는 하위 에이전트를 Hive가 직접 막지 못함. 훅은 세션만 알고 프로세스는 모르므로 `subagent` 표는 같은 세션의 어느 프로세스든 사용 가능. 전달 값은 에이전트가 넣는 값이라 위조의 완전한 차단은 불가(OV170-175와 동일)

## 0.17.0 구조적 측정 불가 예외(OV170-173)

쉬운 설명: API 키로 쓰는 계정처럼 구독 한도 자체가 없는 계정은 Hive가 잴 사용량이 없음. 재지 못한 사용량을 "넉넉하다"고 볼 수는 없으니 이런 계정의 자동 작업은 기본 차단. 사용자가 "이번 세션에서는 자동 작업을 해도 된다"고 분명히 말하면, 자리 2개까지만 쓰는 좁은 허락(예외)을 줌. 허락은 그 세션에만, 정해진 시간 동안만 유효하고, 그동안 모든 보고에 "사용량 미확인 상태"가 붙음([설계 "구조적 측정 불가 예외"](../plans/orchestrator-skill-design.md#구조적-측정-불가-예외7차-ov170-173-결정-34)).

- 대상(호스트가 알려 준 사실만 근거): Claude 전달 값의 `not_applicable`(데스크톱의 API 키·Bedrock·Vertex·gateway 계정), Codex `account/rateLimits/read`의 `apiKey`·`amazonBedrock`·`gcp` 계정과 상한 없는 지출 한도뿐인 계정. 판정은 `hive usage enforce`의 `measurement_class`가 `no-measurement-target`인지로만 함
- 대상 아님(`hive.usage-exception-not-eligible`): 측정값이 있는 세션(데스크톱 Code 탭의 구독 계정 포함, 플러그인이 자동 측정), 일시적 실패(`unavailable` 전달, 낡은 상태 줄 기록), 미확인 환경(Team·Enterprise, Antigravity IDE), 세션 해제를 이미 고른 세션. 이때는 측정을 고치는 것이 해결 방법
- 판정 근거 미확인: 터미널 Claude의 API 키·Bedrock·Vertex와 Gemini API 키로 쓰는 Antigravity는 호스트가 "측정 대상 없음"을 알려 주는 경로를 아직 찾지 못함(상태 줄 입력에는 `rate_limits`가 빠질 뿐 계정 종류 필드가 없고, Antigravity 콜백에도 계정 종류 필드가 없음). 확정 전까지 일시적 실패와 같은 쪽(더 엄격한 쪽)으로 처리. 확인한 경로는 [OV170-173 기록](../research/overhaul/OV170-173.md)
- 순서: 먼저 `hive usage exception grant --kind structural-unavailable --preview --session-id <ID> --process-id <PID> [--target <폴더>]`로 미리보기(결과 `hive.usage-structurally-unavailable`, `data.confirm` 확인 지문, 자리 수, 시간, 근거). 사용자가 이 세션에 한해 분명히 허락했을 때만 `... --confirm <확인 지문>`(결과 `hive.usage-structural-exception`). 이어가기·급함·목표 문구는 허락이 아님(세션 해제와 같은 규칙). 지문은 세션·프로세스·정책 지문·근거·시간 설정에 묶여, 그중 하나라도 바뀌면 다시 미리보기
- 효과: 자동 실행 허가 검사(`hive usage authorize`)가 `hive.usage-structural-exception`으로 통과하고 표(`data.permit`)에 `allowed_slots`(= `min(unknown_pace_slots, 2)`)와 `report_label` 기록. 서로 다른 `slot` 작업은 허락 하나당 2개까지, 세 번째는 거부(같은 작업 ID의 재확인은 같은 자리). 자리를 쓰지 않는 작업(검토자 등)도 같은 표시로 통과. 루프 예산·정책·프로젝트 기준 같은 다른 제한은 그대로
- 보고: 허락 중의 모든 지휘·루프 보고와 현황판에 `report_label`("사용량 미확인 상태", 영어 설정은 `usage unconfirmed`)
- 끝나는 조건: 허락 뒤 12시간(설정 `usage_guard.structural_exception_hours`, 1–24), 정책 변경(방식·하한 등), 유효한 측정 도착(그때부터 일반 규칙), `hive usage exception revoke --session-id <ID>`. 다른 세션·같은 세션의 다른 프로세스(하위 에이전트)·다음 세션은 기록을 쓰지 못함
- 확인: `hive usage exception status --session-id <ID> --process-id <PID>`가 지금 상태(세 결과 코드 중 하나), 쓴 자리 수, 끝나는 시각 표시
- 알림: 허락·종료(만료·정책 변경·측정 도착)·취소 때 `usage-guard` 경로 Discord 알림 1건씩
- 기록: 사용자 루트 `.hive/runtime/usage-exceptions/<세션 요약값>.json`(호스트, 세션 요약값, 프로세스 번호, 정책 지문, 근거, 허락·만료 시각, 자리 상한, 쓴 자리 작업 요약값, 상태). 세션 ID 원문 저장 없음. 손상되거나 없으면 허락 0건
- 세션 해제와의 차이: 세션 해제(`--confirm-session-disable`, `hive.usage-session-bypassed`)는 그 세션의 보호를 통째로 끄며 자리 상한이 없음. 이 예외는 측정 대상이 없는 계정에만, 자리 2개까지만
- 한계: 전달 값은 에이전트가 넣는 값이라 `not_applicable`을 거짓으로 넣는 일을 완전히 막지 못함. 막는 장치는 사용자의 확인 지문과 자리 상한 2

## 0.17.0 도구별·한도별 사용량 보호(수정 3)

사용량 보호가 대표 앱 하나가 아니라 고른 모든 도구(Codex·Claude Code·Antigravity)를 지킴([OV170-053 수정 3](../research/overhaul/OV170-053-fix3.md)).

- 하한: 도구마다 5시간 한도 `five_hour_remaining_percent`와 주간 한도 `weekly_remaining_percent`(각 0~99, 기본 20). 저장 위치 `usage_guard.tools.<도구>`
- 설정: `hive setup --scope user --section usage`가 고른 도구마다 두 하한을 질문(Codex는 Codex Desktop 중단 질문 추가). 명령은 `hive usage-guard set --tool <claude|codex|antigravity> --limit <five-hour|weekly> --threshold <n>`. 결과에 도구·한도별 바꾸기 전→뒤 표시
- 옛 설정 이관(손실 없음): `tools` 항목이 없는 도구는 옛 `host_windows` 값(고르지 않은 한도는 계속 보호 안 함, Antigravity는 하나뿐인 기준을 두 한도에), 그것도 없으면 단일 기준 `stop_remaining_percent`를 두 한도에 적용. 옛 키는 그대로 저장·읽기. 한 도구를 바꾸면 그 도구 항목만 새로 씀
- 기록: 도구마다 사용량 기록 하나(`.hive/runtime/usage-guard/tools/<도구>.json`, 출처·관측 시각·한도별 잔여량). 15분 초과·기록 없음은 "사용량 모름"이며 차단 없음. 예외: Claude에서 선을 넘은 값은 그 한도의 초기화 시각 전까지 유효(아래 "선을 넘은 값의 유효 기간")
- Claude Code: Hive 플러그인의 모드(Claude Code가 직접 실행하는 확장 코드)가 터미널과 데스크톱 Code 탭에서 5시간·주간 사용률을 자동 기록(OV170-245, 사용자 설정 불필요). 터미널 2.1.287·데스크톱 2.1.286 이전 버전은 상태 줄 입력으로 기록. 훅 입력에 `rate_limits`가 있으면 그 값을 먼저 사용, 없으면 무시(OV170-240, 공식 훅 문서에서 미발견, 문서 일부만 확인). Hive 플러그인 훅이 하한 이하에서 도구 실행 거부(`PreToolUse` deny)·요청 차단(`UserPromptSubmit` block)·`continue:false`. 끄기 `HIVE_USAGE_GUARD_HOOK=off`([훅 동의 예외](../architecture/hook-consent.md))
- Antigravity CLI: 상태 줄 사용량 묶음(`-5h`는 5시간, `-weekly`는 주간)으로 기록. `~/.gemini/config/hooks.json`에 `hive usage-guard hook --host antigravity --event PreInvocation|PreToolUse --stdin-json`이 등록되어 있을 때만 자동 중단(`terminationBehavior: terminate`, PreToolUse `deny`). 이 파일의 Hive 변경 없음. IDE·App은 실제 PC에서 훅이 확인될 때까지 알림만
- Codex: 공식 app-server `account/rateLimits/read`로 기록(`hive usage-guard status --refresh`, 실행 중 감시기). 자동 중단은 Hive가 시작한 턴의 `turn/interrupt`만. 0.17.0의 Hive는 app-server 턴을 시작하지 않으므로 지금 Codex는 알림만
- Codex Desktop 중단(비공식): 기본 비활성(기존 설치 포함). 켜기 `hive usage-guard set --tool codex --desktop-stop on` 또는 설정 질문. 켜는 곳마다 두 언어의 비공식 경고(Codex Desktop의 비공개 로컬 통신 방식 사용, 앱 갱신마다 고장 가능) 표시. 꺼져 있으면 감시기가 `codex-ipc`에 연결하지 않고 Codex Desktop은 알림만. 갱신 보고에 한 번 한 줄로 안내. 켜도 서명된 상대 확인(실패 시 연결 거부) 유지
- Discord: 도구와 한도마다 하한에 닿을 때 1회. 하한 위로 돌아오면 다시 알림 가능. 상태 `.hive/runtime/usage-guard/tools/notices.json`
- 상태: `hive usage-guard status`와 `hive doctor`의 `data.usage_guard_tools`가 도구마다 방식(`auto-stop`·`notice-only`·`usage-unknown`·`off`), 기록 출처·나이, 한도별 잔여량·하한을 표시
- 수집 조건 수정: Claude·Antigravity 사용량 기록은 대표 앱이 아니어도 전역 설정에서 고른 도구면 받음(실제 PC 증상: `capture-failure.json`의 `host-not-enabled`)
- 한계: 프로젝트별 기준은 이 도구별 보호에 반영하지 않음(사용자 전역만). 실제 Claude·Antigravity·Codex Desktop에서의 동작은 실제 PC 확인 전

## 0.17.0 감지기 수정과 알려진 한계

감지기는 그대로, Codex 값 해석 두 곳만 수정(OV170-170, [설계 결정 33](../plans/orchestrator-skill-design.md)). 비공개 주소·쿠키·OAuth 토큰·화면 읽기 사용 0건.

- 100% 넘게 쓴 경우: Codex `usedPercent`가 100을 넘으면 남은 0%(소진)로 기록. 이전 동작: 형식 오류로 버려져 측정 없음과 같은 취급, 한도를 넘긴 바로 그때 작업 통과 가능. 음수·숫자가 아닌 값은 계속 형식 오류
- 회복 판단: Codex가 주는 공식 신호로만 판단. `ordinaryUsageAllowed`(계정 전체의 "평소 사용 허용" 여부)와 고른 한도의 `rateLimitReachedType`(막힌 이유). 남은 비율이 올랐거나 초기화 시각이 지났다는 짐작으로는 회복 판정 안 함
  - `true`: 허용. 남은 0%인 한도가 있거나 막힌 이유가 함께 오면 모순으로 보고 막는 쪽 우선(`contradiction` 기록)
  - `false` 또는 막힌 이유 있음: 이미 0%인 한도가 막힌 한도. 0%인 한도가 없으면 모든 한도를 0%로 기록(`blocked-with-remaining-quota`). 재개 목표 시각은 막힌 한도의 초기화 시각
  - `null`: 회복 여부 미상. 비율 상승도 회복 판정 근거 아님
  - 필드가 없는 옛 app-server: 지금까지의 짐작 방식 유지, 결과에 `recovery_source: inferred`
- 같은 판단을 두 곳에서 사용: `hive usage enforce`의 초기화 보호(`detect_usage_reset`)와 감시기의 한도별 초기화 사건(`reset_windows`). 신호가 있으면 감시기도 초기화 시각 경과만으로는 초기화 사건 없음. 앞선 측정이 낡았으면(유효 시간 경과) 그 신호도 비교 대상 제외
- 결과 표시: 허용 결과(`hive.usage-allowed`)의 `data.recovery_source`(`official`·`inferred`)와 `data.recovery`(받은 신호, 막힌 한도, 모순)
- 근거 원문: openai/codex 저장소 `codex-rs/app-server-protocol/schema/typescript/v2/`의 `GetAccountRateLimitsResponse.ts`·`RateLimitSnapshot.ts`·`RateLimitReachedType.ts`(2026-12-16 열람, 마지막 변경 2026-09-02). `ordinaryUsageAllowed` 설명: "Null means unavailable; clients must not infer recovery from percentages or reset times"
- 자율 루프의 하한 정지 뒤 자동 재개(OV170-111): 재개 직전의 새 측정에 공식 신호가 `blocked`·`unknown`인 한도가 있으면 남은 비율이 하한 위여도 대기 유지. 신호가 없거나 `allowed`면 기존 조건(하한 + 5%) 그대로. 읽을 수 없는 신호 값은 `unknown` 취급. `auto-wait-reset`(OV170-167)은 그 항목에서 같은 규칙 적용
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
- 초기화 시각 미상: `resetsAt`이 null·없음이면 "초기화 시각 미상"으로 기록. 판정에는 지나지 않는 표시값(9999-12-31 UTC, `UNKNOWN_RESET_UNIX_SECONDS`) 사용, 낡은 측정 취급 없음. 그 값의 날짜 표시 금지: 자율 루프 하한 정지 알림은 날짜 대신 "사용량 초기화 시각 미상" 표시, 재개 목표 시각 없음
- 초기화 시각 미상 창의 회복: 공식 신호로만 판단. 신호가 없는 옛 app-server에서 남은 비율이 오르면 회복이 아니라 측정 불명(`hive.usage-unknown`) 처리, 자동 실행만 차단. 감시기도 이 창의 초기화 시각으로 초기화 사건 짐작 금지
- 계속 형식 오류인 것: 길이 0·음수·문자열, 같은 자리 두 번(예: 300분 두 개), 지난 초기화 시각(`Stale`)
- 기존 300·10,080·43,200분 창은 결과 변화 없음
- 근거 원문: 이 PC의 codex-cli 0.178.0에서 `codex app-server generate-json-schema --out <폴더>` 실행(2026-12-17)으로 만든 `v2/GetAccountRateLimitsResponse.json`의 `RateLimitWindow`(필수는 `usedPercent`뿐). 모델 제공자 API 호출 0건
- 미확인: 실제 계정이 길이 null·새 길이·초기화 시각 null을 보내는 경우(실측 없음, 고정 자료 시험만). 실측은 OV170-185([OV170-177 기록](../research/overhaul/OV170-177.md))

### Codex 모델별 한도(OV170-178)

Codex 답의 `rateLimitsByLimitId`는 한도를 묶음별로 나눠 보내는 자리. 계정 전체 한도는 `codex` 묶음. 다른 묶음은 특정 모델만의 한도(스키마 설명: `normalModelSlug`는 "이 한도 별칭을 설명하는 모델"). 이전 동작: `codex` 묶음만 읽고 나머지는 버림. 지금: 나머지 묶음을 모델별 한도로 기록.

- 기록 위치: 감지 결과의 `model_windows`. `hive usage enforce`가 허용할 때의 답 `data.model_windows`에도 표시. 묶음이 없으면 이 칸 자체가 없음(기존 결과와 동일)
- 묶음마다 담는 것: 묶음 이름(`limit_id`), 한도 이름(`limit_name`, Codex `limitName`), 모델(`model`, Codex `normalModelSlug`), 창(`windows`, 계정 한도와 같은 규칙: 5시간·주간·길이 미상·지출 한도), 정지 신호(`rate_limit_reached_type`, `spend_control_reached`)
- 정지 신호가 온 묶음: 그 묶음의 창만 남은 0%로 기록. 계정 한도에는 영향 없음
- 읽지 못한 묶음: 버리지 않고 이유(`unreadable`)와 함께 빈 창으로 기록. 이유 값: `malformed`(형식 오류), `limit-id-mismatch`(묶음 이름과 `limitId`가 다름), `plan-mismatch`(요금제가 계정과 다름), `stale`(지난 초기화 시각), `wrong-windows`(창 모양 오류), `no-windows`(창 없음). 읽지 못한 한도는 "넉넉"이 아니라 "알 수 없음"([설계 결정 26](../plans/orchestrator-skill-design.md)). 계정 한도 읽기는 그대로 성공
- 답 전체를 거부하는 경우: 묶음 이름이 비었거나 128자를 넘거나 줄바꿈 같은 제어 문자를 담으면 형식 오류, 묶음이 32개를 넘으면 답이 너무 큰 것으로 처리. 이유: 안전하게 보여 줄 수 없는 답
- 계정 판정에는 미사용: 사용량 확인의 허용·차단, 증거 요약값(`evidence_digest`), 감시기는 계정 한도만 사용. 모델별 판정은 위 "모델별 한도의 판정(OV170-168)"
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

### 감시기의 도구별 범위(OV170-251)

백그라운드 감시기는 Codex만 직접 측정. 다른 도구는 세션이 실행 중에 Hive에 넘긴 마지막 값(`.hive/runtime/usage-guard/tools/<도구>.json`)을 60초마다 확인. Codex 앱이 꺼져 있어도 계속 확인.

| 도구 | 감시기가 하는 일 | 할 수 없는 일과 이유 |
| --- | --- | --- |
| Codex | 15초마다 직접 측정 | - |
| Claude Code | 마지막 값이 하한 이하이면 알림, 초기화 시각 경과 표시 | 세션이 없는 동안의 새 측정. 재려면 Claude 구독 로그인이 필요한데, Hive는 그 로그인의 Anthropic 앱 밖 사용 금지 |
| Antigravity | 마지막 값이 하한 이하이면 알림, 초기화 시각 경과 표시 | 세션이 없는 동안의 새 측정. Hive는 `agy`를 자동으로 실행하지 않고, `agy usage --json`의 답에는 계정·대화 번호 부재. IDE의 값 전달 부재 |

- 표시: `hive usage monitor status`의 `providers`에 도구마다 상태(`above-floor`·`below-floor`·`stale`·`no-value`·`unknown`·`not-selected`), 마지막 값의 시각·나이, 한도별 잔여량과 초기화 경과 여부, 할 수 없는 일의 이유(`limitation`), 한 문장 요약(`summary`)
- 알림: 훅과 같은 기록(`notices.json`)을 사용. 같은 하한 도달의 알림은 먼저 본 쪽이 1회. 규칙과 문구는 아래 "Discord 사용량 보호 알림"
- 15분이 지난 값: 표시만 하고 알림 0건
- 새 제공자 접속, 호스트 프로그램 실행, 로그인 파일 읽기 없음. 작업 중단은 지금처럼 각 도구의 훅 담당
- 제외: Claude만 쓰는 사용자의 감시기 켜기(지금은 Codex 설치 필요), macOS·Linux(OV170-232)

### 갱신 중 감시기 보호와 옛 켜기 기록(OV170-249, OV170-250)

- `hive update`가 감시기를 잠시 멈춘 동안 다른 `hive` 명령의 감시기 변경 0건. 갱신이 직접 다시 시작
- 이전 갱신이 감시기를 끈 채 끝났으면 다음 `hive update`가 다시 켬. 사용자가 직접 끈 감시기는 꺼진 상태 유지
- 읽을 수 없는 옛 켜기 기록(정식판 0.14.0–0.16.1과 시험판 14번까지의 형식 포함)은 백업 뒤 `.hive/quarantine/`으로 옮김. 옮긴 위치는 켜기·끄기 결과의 `quarantined`에 표시. 옛 동의는 다시 쓰지 않으므로 켜기에는 새 미리 보기와 동의 필요
- 감시기 설정·상태 파일의 쓰기가 끝나지 않은 흔적이 있으면 기록을 옮기지 않고 지금처럼 거부

### 선을 넘은 값의 유효 기간(OV170-240)

- 규칙: Claude에서 사용자가 정한 선을 넘은 측정값은 그 한도의 초기화 시각 전까지 유효. 이유: 한 창 안의 사용량은 증가만 가능
- 선: `auto`는 주간 하한과 0% 소진, `hard-cap`은 보호하는 한도의 기준과 0% 소진
- 제외: 선 위의 오래된 값(지금도 넉넉하다는 근거 없음), 초기화가 지난 값, Codex·Antigravity
- 새 측정값이 있으면 언제나 새 값 우선. 예: 제공자가 한도를 일찍 풀어 준 뒤의 다음 측정
- 적용: 자동 작업 검사, `hive usage enforce`·`status`, Claude 훅. `auto`에서 직접 시킨 일은 계속 진행

### 사용량을 잴 수 없는 환경의 한 번 알림(OV170-240)

`auto` 방식인데 플러그인도 상태 줄도 값을 주지 못하면 "이 화면에서는 사용량을 잴 수 없어 자동 작업을 멈추지 않음"을 설정 때 한 번, 첫 사용 때 한 번 표시. 위치는 결과의 `data.unmeasured_notice`

- 설정 때: `disableAllHooks`가 켜졌거나, 상태 줄 연결 없이 터미널 Claude Code가 2.1.287보다 오래된 경우
- 첫 사용 때: Claude 세션의 셸에서 그 세션의 `hive usage enforce`를 실행했는데 측정값이 없는 경우. 플러그인은 셸 명령 직전에 값을 보내므로, 그때 값이 없으면 잴 수 없는 환경
- 표시 제외: 최근 24시간 안에 다른 화면(예: 데스크톱 앱)이 잰 기록, 확인되지 않은 Claude Code 버전, `hard-cap`, 방식 선택 대기 중
- 자동 작업(OV170-246): 첫 사용 조건을 만족하는 터미널 세션은 작업자 자리 예약·`hive usage authorize`·`hive msg flow` 통과. 다른 화면의 최근 기록이 있어 알림이 미뤄졌으면 첫 자동 작업 때 한 번 표시. 허가 기록에는 `measurement_trust: unmeasured`
- 그대로인 제한: 작업자 수 상한(기본 3, overclock 중에도 유지), 디스크 기준, 기준에 닿은 측정값. 데스크톱 앱은 전달 도구 `get_usage`가 있으므로 `hive.usage-relay-required`로 전달 요청

### 데스크톱 앱의 에이전트 전달 측정(OV170-175)

플러그인 모드가 막혔거나 아직 첫 응답이 없는 데스크톱 세션의 예비 방법(OV170-245 이전의 유일한 방법). 에이전트에게 전달을 시키는 곳은 거부된 자리 예약(`hive session slot claim`의 `next_action`) 한 곳뿐(OV170-240). 앱이 에이전트에게 주는 도구 `get_usage`의 답을 에이전트가 그대로 Hive에 넘김. Hive는 그 값이 진짜인지 증명하지 못하므로 "더 조심하는 쪽으로만" 사용([설계 결정 35](../plans/orchestrator-skill-design.md#에이전트-전달-측정8차-ov170-175-결정-35)).

- 전달: `get_usage` 답 JSON 원문을 표준 입력으로 `hive usage relay --host claude --source ccd.get_usage --session-id <id> --process-id <pid> --stdin-json [--target <폴더>]`. 요약하거나 고친 값은 거부
- 형식 검사: 아는 형식 판(`ccd.get_usage/2026-12-16`, 실제 답 고정 자료 `tests/fixtures/usage-control/ccd-get-usage-max-2026-12-16.json`)만 수용. 모르는 필드, 0–100 밖 비율, 지난 초기화 시각, 모르는 한도 이름, 숫자만 든 요약은 `hive.usage-relay-schema-unknown`으로 거부하고 기록 0건. 이때는 `hive update --check`로 Hive 갱신 확인, 그동안 자동 작업은 측정 없음으로 처리
- 한도 이름: `5-hour limit` → 5시간(300분), `Weekly · all models` → 주간(10,080분), `Weekly · <모델>` → 모델별 주간(계정 판정에는 미사용, 모델별 판정은 OV170-168). 5시간 한도가 시작 전(`percentUsed` 0, 초기화 시각 없음)이면 남은 100%로 기록
- 상태: `ok`만 측정. `not_applicable`은 "측정 대상 없음", `unavailable`은 일시적 실패로 기록하고 앱의 설명 문구 보존
- 시각과 묶음: 받은 순간 Hive 시계로 기록, 120초 동안 유효. 세션 ID와 프로세스 번호에 묶임. 같은 세션의 다른 프로세스나 다른 세션·하위 에이전트의 값은 거부(`hive.usage-relay-session-mismatch`)
- 저장: 한도 이름·비율·초기화 시각·상태만. 요금제 이름·추가 사용량·문맥 창은 검사 대상일 뿐 저장 제외. 저장 위치는 상태 줄 기록 옆 `relayed/` 폴더
- 더 조심하는 쪽으로만: 초기화 전인데 사용률이 직전 전달보다 2점 넘게 줄면 거부(`hive.usage-relay-regression`)하고 직전 값 유지. 소진(100%)은 즉시 반영. 상태 줄 측정이 함께 있으면 상태 줄 우선, 전달 값이 더 낮으면 그 값 적용
- 자동 작업의 자리: 전달 값만 있는 세션은 자리 최대 `relayed_max_slots`(설정 `usage_guard.relayed_max_slots`, 1–3, 기본 3, OV170-244 이전 기본 2). 사용자가 켠 overclock 중에는 이 상한 해제(120초 안의 전달 값은 그대로 필수). 순서는 자리 예약 먼저, `hive.usage-relay-required`로 거부될 때만 안내대로 전달한 뒤 다시 예약
- 사용량 확인(`hive usage enforce`): 지역 측정이 없으면 그 세션의 새 전달 값으로 판정. 전달이 120초보다 오래되면 원인 `relay-required` 표시, 전달 요청 없음
- 직접 요청: 전달 없이도 진행(기존 경고 뒤 계속)
- 하지 않는 일: 앱의 비공개 주소·쿠키·인증 파일 읽기, 에이전트가 요약한 숫자 받기
- 한계: 전달 값은 에이전트가 넣는 값이라 위조를 완전히 막지 못함. 막는 것은 "넉넉하다고 속여 더 많이 쓰는 방향"뿐. `extraUsage`가 켜진 계정의 답 형식과 `not_applicable`·`unavailable` 답의 실제 형식은 미확인([OV170-175 기록](../research/overhaul/OV170-175.md))

### 알려진 한계

"측정 불가"는 공식 경로를 다 찾아봐도 값이 없는 경우, "측정 대상 없음"은 구독 한도 자체가 없는 계정, "미확인"은 아직 실제로 확인하지 못한 경우. 미확인은 측정 불가로 치지 않고 확인 전까지 더 조심하는 쪽(일시적 실패와 같은 취급)으로 다룸.

| 경우 | 분류 | 근거 |
| --- | --- | --- |
| Claude 데스크톱 앱 Code 탭(Pro·Max·Ultra) | 측정 가능(플러그인 자동 측정, 예비로 에이전트 전달) | 플러그인 모드가 5시간·주간 한도를 기록(위 "Claude 플러그인의 자동 측정"). 예비 방법은 앱이 에이전트에게 주는 도구 `get_usage`가 5시간·주간·모델별 주간 한도를 줌. 에이전트가 답 원문을 `hive usage relay`로 전달(아래 "데스크톱 앱의 에이전트 전달 측정") |
| Claude 터미널의 모델별 주간 한도 | 측정 불가(`auto`는 `unknown` 표시와 그 모델 자리 2개 상한) | 상태 줄 입력에 `five_hour`·`seven_day`·`spend_limit`만 있음. `claude --help`에 사용량 명령 없음 |
| Claude API 키·Bedrock·Vertex | 측정 대상 없음 | 구독 한도가 없는 계정. `get_usage`도 `not_applicable` |
| Claude gateway | 터미널은 지출 한도만 측정 가능(OV170-179), 데스크톱은 측정 불가 | 상태 줄 `rate_limits.spend_limit`(2.1.251 이상, 100 초과는 소진). 실제 계정 입력은 미확인. 데스크톱 `get_usage`는 gateway에서 `not_applicable` |
| Claude Team·Enterprise | 미확인 | 도움말 문서상 Team과 좌석제 Enterprise는 5시간·주간 한도가 있고, 사용량 과금 Enterprise는 좌석별 한도가 없음. 상태 줄 문서의 `rate_limits` 대상은 Pro·Max·Ultra뿐. 계정이 없어 실제 답은 미확인([OV170-171 기록](../research/overhaul/OV170-171.md)) |
| Codex API 키 로그인 | 측정 대상 없음 | 구독 한도가 없는 계정(`WrongProvider`) |
| Codex 길이 미상 한도(길이·초기화 시각 null, 새 길이) | 측정 가능(OV170-177). 속도 계산만 불가 | 남은 비율·하한·공식 회복 신호 사용. 실제 계정 응답은 미확인(OV170-185) |
| Codex 모델별 한도(`rateLimitsByLimitId`의 `codex` 외 묶음) | 측정 가능(OV170-178). 모델별 판정에 사용(OV170-168) | 묶음마다 `limitName`·`normalModelSlug`와 창. 이 PC의 Plus 계정에는 `codex` 묶음만 와서 실제 모양은 미확인(OV170-185) |
| Codex gateway 계정(`individualLimit`) | 측정 가능(OV170-176). 상한이 `unlimited`이고 다른 창이 없으면 측정 대상 없음 | `individualLimit`의 남은 비율·초기화 시각, 정지 신호 `spendControlReached`. 실제 계정 응답은 미확인(OV170-185) |
| Antigravity `agy usage --json` | 0.17.0 미사용 | 1.5.32에서 1회 실측(2026-12-17): 대화 없이 4개 묶음의 남은 비율·초기화 시각을 줌. 출력에 계정·대화 값이 없어 측정 원천으로 넣지 않음([OV170-181](../research/overhaul/OV170-181.md)) |
| Antigravity IDE | 미확인 | 사람이 여는 IDE 대화에서 확인 예정(OV170-186) |
| 한 세션 안 하위 에이전트 각각의 문맥 사용량 | 미확인 | 공식 필드를 찾지 못함 |

확인한 경로(2026-12-16, Windows 11 PC):

| 곳 | 방법 | 결과 |
| --- | --- | --- |
| 호스트 도구 | Claude Code 데스크톱 앱 세션에서 지연 로드 도구 조회(ToolSearch) | `mcp__ccd_session_mgmt__get_usage` 있음. 설명에 5시간·주간·모델별 주간 한도, `not_applicable`(API 키·Bedrock·Vertex·gateway), `unavailable` 구분 |
| CLI | `claude --help`(2.1.337), `agy --help`(1.5.21) | 둘 다 사용량 명령 없음. `agy`는 1.5.22부터 `agy usage` 있음(2026-12-17, 1.5.32에서 확인) |
| CLI 형식 | Codex 0.178.0 스키마는 위 openai/codex 저장소의 생성 스키마로 확인, 지출 한도는 `codex app-server generate-json-schema`(codex-cli 0.178.0, 2026-12-16)로 확인 | `SpendControlLimitSnapshot`(`limit`·`used`·`remainingPercent`·`resetsAt`·`unit`), `spendControlReached` |
| 상태 줄 입력 | 공식 문서 [Status line](https://code.claude.com/docs/en/statusline) | `rate_limits`는 Pro·Max·Ultra 또는 gateway에서만, 모델별 필드 없음, `spend_limit`은 100 초과 가능 |

- 이 표의 환경에서 방식을 고른 뒤의 자동 작업은 측정 없음으로 시작 0건(`hive.usage-unknown-automatic`, OV170-165). "측정 대상 없음"인 계정은 `hive.usage-structurally-unavailable`로 막히고, 사용자가 그 세션에 한해 허락하면 아래 "구조적 측정 불가 예외"로 자리 2개까지 진행

## 0.17.0 Discord 사용량 보호 알림

- 사용량 보호의 창·콘솔·대화 상자·알림 배너 표시 없음(모든 OS). 0.16.x의 Windows PowerShell 알림 창(`notice.ps1`) 제거([OV170-053](../research/overhaul/OV170-053.md))
- 알림 경로: Hive 봇 하나가 보내는 Discord 사용량 알림(`usage_guard.discord.enabled`, 기본 채널 ID `usage_guard.discord.default_channel_id`, 사용자가 고른 종류만 따로 채널 `category_channels.<종류>`; `usage-guard` 종류가 따로 없으면 기본 채널). 토큰은 고정 이름 `HIVE_DISCORD_BOT_TOKEN`의 사용자 환경 변수. 웹후크 없음. 설정: `hive setup --scope user --section notifications`
- 보내는 사건은 실제로 잰 값에 근거한 것뿐: 하한 도달과 초기화. Codex·Claude·Antigravity 모두 같은 모양. 한도마다 따로 기록해 하한 도달 1회, 하한 위로 회복된 뒤 다시 도달하면 다시 1회
- 초기화 알림: 주간 한도는 새 값으로 확인될 때마다 1회. 5시간 한도는 하루에도 여러 번 초기화되므로 그 한도가 하한에 닿았던 때만 1회. 하한에 닿은 한도의 초기화 시각이 지났는데 새 값이 없으면 시각 경과 알림 1회, 그 뒤 도착한 새 값은 알림 제외
- 중단과 알림의 관계: 중단은 Codex Desktop 중단을 켠 때만 요청. 요청했을 때만 중단 요청 문구와 결과 알림 1회, 아니면 알림만 보냈고 작업은 계속된다는 문구. 초기화 때의 중단 요청은 돌아가는 작업이 1건 이상일 때만([후속 기록](../research/overhaul/OV170-053-reset.md))
- 보내지 않는 것(유지관리자 결정 2026-12-23): 측정 실패, 측정 불가, 감시기 상태 확인 불가, 감시기 멈춤과 시작 실패. 세 도구 모두. 이런 오류로 작업 중단 0건. 볼 수 있는 곳은 `hive usage monitor status`와 새 세션 시작 안내 한 줄뿐. 옛 설정 `midway.observation_failure: stop`은 그대로 읽지만 `warn`과 같은 뜻이고, 설정 질문에서도 제거. 시작 전 검사의 `preflight.observation_failure`는 별개(OV170-246)
- 문구: 구분선을 빼고 5줄 이하. 첫 줄에 도구, 한도, 남은 양. 모르는 값은 줄 자체를 생략, 5분 넘은 값은 측정 시각 표시. 사건 번호와 내부 용어 없음(사건 번호는 상태 명령에서 확인). 시작 전 검사가 작업을 막은 알림도 같은 모양이며 사용자가 고른 `message_fields`만 추가
- 전송은 별도 스레드의 제한 시간 있는 요청. 작업 중단·감시기 심장 박동의 지연 없음
- Discord 미설정·전송 실패: 창 대신 감시 상태에 기록. `hive usage monitor status`의 `usage_guard_notice.undelivered`와 다음 세션 시작 안내 한 줄(프로젝트마다 한 번)에 표시
- 저장된 알림 선택 `usage_guard.popup_enabled`는 Discord 알림 요청으로 해석. Discord 사용량 알림을 켜 두면 이 선택 없이도 전송
- Windows 예약 작업: `conhost.exe --headless`로 감시기를 창 없이 시작. `hive update`가 옛 `powershell.exe -WindowStyle Hidden` 예약 작업을 정확히 지우고 새 방식으로 등록
- 옛 감시기 사본 교체: 성공한 모든 갱신(`hive update`, 설정 갱신 완료)과 `npm install -g` 뒤 첫 일반 명령이 저장된 감시기 버전이 지금 프로그램보다 낮으면 같은 절차(소유 확인·실행 파일 배치·예약 작업 교체·정상 관측 확인)로 교체. 고른 호스트와 무관, 같은 버전의 호스트 설치 기록 하나 필요. 읽기 전용 명령(`--check`·`--help`·`--version`, `doctor`, `check-target`, `knowledge prompt-context`)과 훅은 제외, 더 낮은 프로그램으로의 교체 없음, 실패 뒤 10분 재시도 대기. `hive doctor`의 `data.usage_monitor`와 `hive usage monitor status`의 `program_version`·`monitor_version_matches`로 버전 확인
- 결정 질문에 답할 사람: `usage_guard.discord.allowed_user_ids`(Discord 사용자 ID 0–8개). `hive discord register` 또는 설정의 "결정 질문에 답할 사람" 단계에서 봇 메시지의 ✅를 처음 누른 사람을 저장. 찾은 ID를 항상 표시. 반복 작업 scorecard의 `decision_channel.allowed_user_ids`가 있으면 그 목록 우선, 어디에도 없으면 `hive.loop-decision-users-not-configured`와 Discord 호출 0건([OV170-074](../research/overhaul/OV170-074.md))
- 채널 고르기: 봇이 가져온 목록에서 이름으로 선택. 다른 메시지 종류에 이미 고른 채널도 목록에 남기고 다른 글자 색으로 표시
- 메시지 구분: 모든 Hive Discord 메시지 맨 앞에 굵은 구분선(`━━━━━━━━━━━━━━━━━━━━━━━━`) 한 줄
- 답이 없을 때: `usage_guard.discord.no_reply_mode`(`auto`·`manual`·`independent`, 없으면 `auto`)와 기다리는 시간 `usage_guard.discord.decision_wait_seconds`(60–86400초, 없으면 1800초). 설정의 "답이 없을 때"·"기다리는 시간" 단계(30분·1시간·4시간·24시간·분 단위 직접 입력)에서 선택, Discord 알림을 끄면 함께 제거([OV170-075](../research/overhaul/OV170-075.md))
  - 자동: 루프를 시작하는 AI 에이전트가 루프마다 `decision_channel.on_timeout`을 정함. 중요하거나 되돌릴 수 없는 결정은 `pause`, 나머지는 `independent-work`
  - 직접 승인: 모든 질문에 `pause`. 질문부터 답까지 모든 작업 정지, 백그라운드 에이전트 실행 금지, `hive loop wait`(모델 호출 없는 감시, 기본 30초·10–300초 간격)로 대기. 대기 중 `hive loop record`의 `continued`·`planned`·`critiqued`는 `hive.loop-decision-holding`으로 거부. 자동에서 루프가 `pause`를 고른 질문도 같은 대기
  - 독립 작업: 모든 질문에 `independent-work`
  - 시간: 점수표의 `timeout_seconds`가 있으면 그 값, 없으면 저장 값, 둘 다 없으면 30분. 저장 값이 상한이라 더 긴 점수표 값은 저장 값으로 줄임
  - 시간 초과로 멈춘 루프: 이후 Discord 반응 무시. AI 에이전트 세션에서 받은 답을 `hive loop resume --choice <선택지>`로 기록하고 재개
- 작업자 자리 현황판([OV170-169](../plans/active/0.17.0-usage-auto.md)): orchestrator가 작업자를 나눠 쓸 때 자리 상태를 메시지 1개로 보여 줌
  - 켜기: 설정의 "자리 현황판" 단계에서 켜기(`usage_guard.discord.dashboard: on`, 기본은 끄기). 채널은 `orchestrator` 종류 채널, 없으면 기본 채널. 둘 다 없으면 한 번만 알리고 현황판 없이 계속
  - 내용: 저장소 이름과 지휘 세대, `auto` 상태 한 줄, 한도별 남은 양 막대와 초기화 시각, 자리마다 작업 ID·상태·모델·크기·경과 시간, 작업자 세션의 문맥 사용량(출처 표시), 하위 에이전트는 "측정 없음". 파일 내용·절대 경로·계정 이름·지시서 본문 제외
  - 수정: 자리 명령(`claim`·`update`·`release`·`takeover`) 때만 같은 메시지를 고침. 감시 프로그램 없음. 두 수정 사이 최소 60초(`dashboard_min_interval_seconds`, 10–3600초). 간격 때문에 건너뛴 수정은 다음 자리 명령에서 보내고, 마지막 자리 반환·넘겨받기·정지는 바로 보냄. 메시지를 지우면 다음 수정 때 새로 1개 만듦
  - 새 알림: `auto` 상태가 나빠질 때만 1개(`small-only` < `defer-large` < `wait-reset` < 측정 불명). 좋아지면 수정만. 주간 하한·소진 정지는 기존 사용량 보호 알림 1건만 보내고 현황판은 수정만
  - 실패: 수정이 실패해도 자리 명령은 성공. 실패는 결과의 `data.warnings`와 `.hive/runtime/orchestrator/discord-dashboard.json`에 남고, 3번 연속 실패하면 orchestrator가 사용자에게 한 번 알림
  - 언급 막기: 모든 전송과 수정에서 언급 허용 목록이 비어 있고, 작업 ID의 `@`·백틱·링크 문법은 글자 그대로 보임
- 실제 PC 확인 절차: [OV170-053 PC 확인](../research/overhaul/OV170-053-local.md)

## 개발0.13.1 보정

- 중간 감시를 켠 경우에만 기존 하한을 직접 중단에 연결. 최초 관측이 하한 이하인 실행도 대상, 소유 대화의 위치·부모·정책 확인 선행
- 확인된 같은 하한 사건의 직접 재개·새 메시지 허용. 다른 대화·자동 실행과 0% 보호로 허용 전달 금지
- 지속 연결 실패 시 새 프로세스의 보조 조회. 어느 경로든 유효한 관측이면 정상, 연속 60초 기준 유지. 새 외부 도구·자격 증명 수집 없음
- `status`에서 설정 활성 여부와 실제 제어부 생존·버전·관측 경로·실패·전환 상태를 따로 확인
- 갱신 시 기존 감시 선택·기록 보존, 고정 실행 파일·소유 예약 작업 교체와 정상 관측 확인. 실패 시 미완료 표시, 데이터 삭제 재설치 금지
- Codex에 “중간 중단 감시를 꺼 줘” 요청: 기존 `disable` 대행과 `status` 확인. 프로젝트 밖에서도 사용 가능, 사용자 PowerShell 입력 불필요. 일반 하한 보호 해제와 구분
- [현재 검증](../research/usage-guard-0.13.1.md): 30분 조회·자동 회귀 완료, 현재 앱의 새 긴 추론·셸 중단과 공개 시험·설치 수용은 별도
