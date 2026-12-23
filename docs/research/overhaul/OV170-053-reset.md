# OV170-053 후속 — 일하지 않을 때의 초기화 알림과 옛 감시기 교체

- 기준일: 2026-12-11, 실행 장소: local(Windows 11). 브랜치 `fix/ov170-053-usage-guard-reset`(`origin/develop` 97c87b24 기준)
- 계기: 이 PC의 실제 Discord 알림. 이유 `usage-reset`, `stop_error` `desktop-control-unavailable`, 문장 "사용량 보호가 Codex 작업 중단을 시도했지만 데스크톱 제어 연결이 없어 요청하지 못했습니다". 감시기 시작 5초 뒤 발송
- 원인(읽기 전용 진단): `~/.hive/runtime/usage-monitor/bin/`의 옛 test.16 감시기 사본이 보냄. 감시기 코드는 test.18과 동일
  - `state.rs`: 초기화(`rollover || detect_usage_reset`)면 `alert_due`로 멈춤 판단. 데스크톱 제어가 끊기면 `alert_due`가 늘 참이라 돌아가는 작업 0건이어도 알림
  - 시작 직후 첫 관측을 옛 사본이 남긴 기준값과 비교해 초기화로 판단
  - `alert.rs`: 감시 대상 이름이 `local-windows-codex`로 고정, 문장이 "중단을 시도"
  - 옛 사본은 실행 거부, 교체 없음. 교체는 Codex를 고른 `hive update --scope user`에서만 실행(`user_install.rs` `finish_command`)
  - "데스크톱 제어"는 Codex Desktop의 `codex-ipc` 파이프(`desktop.ps1`)

## 승인 범위 (2026-12-11 사용자 승인)

1. 초기화 때 멈춤은 알려진 작업이 돌아갈 때만. 돌아가는 작업이 없으면 "중단 시도" 알림 금지
2. 감시기 시작·교체 뒤 첫 관측은 기준값 재설정만. 옛 사본의 기준값이 있어도 초기화·기간 전환 사건 아님
3. 제외: 도구별 사용량 보호(아래 결정 참고, 이 PR 밖)
4. 문장: Codex Desktop 연결이 없으면 그 사실 그대로("Codex Desktop 연결 없음, Codex 작업 확인·중단 불가"). "중단 시도" 금지. 한국어·영어 문장 동시 수정
5. 감시기 교체: 성공한 모든 갱신 경로가 옛 사본을 교체하고 예약 작업 재시작. 호스트 선택과 무관. `hive doctor`·`hive usage monitor status`에 감시기 버전과 불일치 표시

## 2026-12-11 추가 결정

- 수정 3(도구별 사용량 보호)은 이 PR 밖, 읽기 전용 조사표와 계획 대기. 범위: Hive가 설치된 모든 호스트, 도구별 하한(기본 남은 20%), 공식 중단 수단이 있는 도구만 자동 중단, 사용량은 호스트 공식 제공 경로만
- Claude 기본 호스트 조건의 사용량 수집 차단은 제품 결함: 수정 3 PR에서 고친 뒤 선택된 Claude 호스트면 수집 허용
- Claude Agent SDK는 사용량 읽기에서 제외(약관)
- `codex-ipc` 결정은 사용자 답 대기

## 설계

### 1. 일하지 않을 때의 초기화

- 멈춤 조건: 데스크톱 제어 연결 상태에서 받은 돌아가는 작업 수(`active_turns`)가 1 이상. 연결이 끊겨 작업 수를 모르면 "알려진 작업 없음"으로 판단
- 선택: Discord 알림 없음. 사건 기록만 남김
  - 기록: `incident`에 이유 `usage-reset`, `stop_method` `not-needed`, `notification` `not-sent`, `targeted_turns` 0, `stop_error` `no-known-running-work` 또는 `desktop-control-unavailable`. 중단 요청·결과 알림 대상이 되지 않도록 요청·완료 시각을 감지 시각으로 기록
  - 이유: 아무것도 멈추지 않은 사건은 사용자가 할 일이 없음. 기록은 `hive usage monitor status`의 `state.incident`로 확인
  - 진행 중인 다른 사건(중단 요청 뒤 60초 안, 결과 미기록)은 덮어쓰기 금지
  - 새 상태 필드 없음(OV170-078과 같은 이유: 옛 감시기가 상태 파일을 읽지 못하는 일 방지)
- 데스크톱 제어 없는 감지기 무응답 알림(OV170-078의 하루 1회)은 그대로

### 1a. 한도별 초기화 (2026-12-11 사용자 정정)

- 5시간 초기화는 5시간 한도만 다시 채움, 주간 남은 양 변화 없음. 주간 남은 양 증가는 주간 초기화에서만
- 한도마다 따로 판정(기간 전환 또는 남은 양 증가). 사건 이유: 5시간만이면 `five-hour-reset`, 주간이 포함되면 `weekly-reset`, 그 밖의 제공자 한도는 `provider-reset`
- `Incident.reset_windows`(빈 값이면 기록 생략)에 초기화된 한도 목록. 옛 `usage-reset` 기록은 계속 읽고 같은 초기화로 취급
- 중단 조건(알려진 작업)과 첫 관측 재설정은 한도마다 같은 규칙. 재설정은 두 한도 모두 포함, 어느 한도의 사건도 없음
- 알림 머리 문장과 원인 줄에 한도 이름(한국어·영어). 5시간 사건의 원인 줄에 주간 한도 변화 없음 명시
- 범위 밖: 한도별 하한(`five_hour_remaining_percent`·`weekly_remaining_percent`)은 수정 3 PR

### 2. 시작 뒤 첫 관측

- 감시기 프로세스 메모리의 표시 하나(`controller_scoped`). 첫 정상 관측은 비교 없이 기준값만 교체, 이후 관측부터 비교
- 계정 변경 확인은 그대로(독립 관측 요구)
- 상태 파일 형식 변경 없음

### 4. 문장

- 머리 문장(영어): "Codex Desktop is not connected, so Hive could not check or stop Codex work." 한국어는 같은 뜻(`alert.rs` `unavailable_headline`)
- 상태 줄(영어): "Codex Desktop not connected; could not check or stop. Check Codex manually." 한국어는 같은 뜻(`alert.rs` `stop_status`)
- 세션 시작 한 줄(미전달 알림)도 같은 머리 문장

### 5. 감시기 교체

- `usage_monitor::refresh_stale`: 저장된 감시기 버전(`config.json`의 `version`)이 지금 프로그램 버전과 다르면 기존 `upgrade_existing`과 같은 절차로 교체. 같으면 쓰기 없음. 설정 파일이 없으면 즉시 종료(파일 존재 확인 1회)
- 호출 위치
  - `hive update`(모든 형태)와 설정 갱신 완료(`__complete-user-update`): `first_run::after_command`
  - npm 재설치 뒤 첫 일반 명령: `first_run::before_command`의 끝. 읽기 전용 명령(`--check`·`--help`·`--version`, `doctor`, `check-target`, `knowledge prompt-context`)과 훅은 제외
  - `hive update --scope user`: Codex 선택 조건 삭제, 호스트와 무관하게 `upgrade_existing`
- 설치 확인: 감시기 교체는 Codex 설치 기록 대신 지금 버전과 같은 호스트 설치 기록 하나(Codex·Claude·Antigravity)를 요구
- 실패 처리: 일반 명령은 결과를 바꾸지 않고 stderr 한 줄. 실패 기록(`upgrade.json`의 `phase: incomplete`) 뒤 10분 안에는 재시도 없음
- 개발 빌드 보호: 자동 경로(앞의 두 훅)는 배포 빌드에서만 실행. 개발·시험 빌드가 실제 사용자 폴더의 감시기를 바꾸는 일 방지. `HIVE_FIRST_RUN_MIGRATION=off`도 존중
- 표시: `hive doctor`의 `data.usage_monitor`(`installed`·`monitor_version`·`program_version`·`version_matches`)와 불일치 시 안내 문장. `hive usage monitor status`의 `program_version`·`monitor_version_matches`

## 확인 계획

- 1: 제어 끊김·작업 0건 초기화가 멈춤·알림 없이 사건만 기록, 제어 연결·작업 1건 이상이면 멈춤 유지
- 2: 옛 기준값 위 첫 관측은 사건 없음, 두 번째 관측의 초기화는 사건
- 4: 두 언어 문장에 "Codex Desktop"과 확인·중단 불가 포함, "시도"·"tried" 없음
- 5: test.16 형태 설정·상태와 지금 바이너리 → 가짜 예약 작업으로 교체·버전 보고. 같은 버전은 아무것도 안 씀. 읽기 전용 명령 분류 유지. 진단 버전 표시
- 로컬: `cargo fmt --check`, `cargo clippy`, `cargo test`, 사용량 보호·문서·문체 Python 검사. CI 세 OS

## 결과

| 항목 | 증명 시험 |
| --- | --- |
| 1 | `state.rs`: `a_reset_without_a_running_turn_is_recorded_without_a_stop_or_notice`, `a_reset_without_desktop_control_never_claims_a_stop_attempt`, `a_reset_with_known_running_work_still_requests_a_stop`, `an_idle_reset_never_replaces_an_unfinished_recent_stop` |
| 1a | `state.rs`: `a_five_hour_rollover_with_weekly_unchanged_is_a_five_hour_reset_only`, `a_weekly_reset_is_a_weekly_event`. `alert.rs`: `reset_notices_name_the_limit_that_reset_in_both_languages` |
| 2 | `state.rs`: `the_first_reading_after_a_start_only_rebaselines_over_an_old_copys_baseline`, `a_failed_first_reading_keeps_the_saved_baseline_for_the_next_try`, `a_restart_or_upgrade_raises_no_event_for_either_limit` |
| 4 | `alert.rs`: `without_desktop_control_the_notice_asks_for_a_manual_check`(세 호스트·두 언어·세션 시작 한 줄) |
| 5 | `upgrade.rs`: `a_test16_monitor_copy_is_replaced_and_its_version_reported`, `refresh_never_moves_a_monitor_to_an_older_program_and_waits_after_a_failure`, `version_report_is_read_only_and_absent_without_a_monitor`, `monitor_update_accepts_any_host_installation_of_this_version`. `first_run.rs`: `monitor_refresh_runs_only_after_updates_and_before_ordinary_commands`, `monitor_refresh_line_names_the_new_version_or_the_failure_in_both_languages`. `main.rs`: `doctor_flags_a_usage_monitor_copy_that_differs_from_the_program` |

- 로컬 확인(2026-12-11, Windows 11 Pro 10.0.26300, 실제 실행): `cargo fmt --all --check` 통과, `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings` 통과, `cargo test --workspace --all-targets --all-features --locked` 2245개 통과·0개 실패·6개 무시, Python 문서 lane 186개 통과(2개 건너뜀), `test_usage_notice`·`test_usage_monitor`·`test_monitor_qualification`·`test_static_contracts` 85개 통과
- 시험은 모두 임시 폴더와 가짜 예약 작업 호출. 실제 `~/.hive`·예약 작업·Codex Desktop 미사용
- 미증명: 실제 PC의 예약 작업 교체와 Discord 무알림 확인(배포 빌드 필요, 다음 번호 시험판 뒤 local), macOS·Linux는 감시기 없음(설정 파일이 없어 교체 경로가 즉시 종료)
- 남은 위험: 첫 일반 명령의 교체는 정상 관측 확인 때문에 최대 70초 걸릴 수 있음(버전마다 1회, 실패 뒤 10분 대기)
