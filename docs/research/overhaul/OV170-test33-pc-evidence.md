# 시험판 33번 Windows PC 근거 모음(2026-12-26)

- 쉬운 요약: 사람 없이 이 PC에서 확인할 수 있다고 본 항목 아홉 개의 실제 확인. 모델 거부(312)와 확인 못 한 앱의 종료 번호(330)는 실제 설치에서 통과. 질문 없는 갱신(304), 끊긴 갱신 표시(306), 사용자 수정이 있는 프로젝트(346)는 격리 폴더에서 통과. `npx` 구제(217)는 영어 설정에서만 통과하고 한국어 설정에서는 실패. 겹친 갱신(336)은 프로그램 교체가 겹칠 때 하나가 실패. 모니터를 켠 갱신(345)은 미실행
- 근거: [상태 점검](0.17.0-status-audit-2026-12-26.md)의 "사람 없이 이 PC에서 확인할 수 있을 항목"

## 확인 환경

- Windows 11 Pro 10.0.26300, x64. 공개된 `0.17.0-test.33`(실행 파일 지문 `670a543be5b2…`), 출발 버전은 공개된 `0.17.0-test.32`(`eac0f5d7b107…`)
- 실제 설치: 읽기 명령(`--version`, `doctor`, `roster models`, `install --validate`)만 사용. 확인 전후 설치 파일의 크기·수정 시각과 예약 작업 목록 동일, 버전 33번 그대로
- 격리 실행: `scripts/isolated_home.py`로 홈·앱 자료·npm 폴더를 임시 폴더로 바꾸고 `HIVE_USER_ROOT_FENCE` 적용. 앱 셋은 갱신 행렬의 대역이며 실제 앱 아님
- 버린 실행 하나: 격리 폴더의 PATH에 실제 `codex` 명령이 남아 "Codex 없음" 칸이 그 명령을 임시 홈에서 호출. 로그인·대화·실제 설정 변경 없음. PATH를 고쳐 다시 실행한 결과만 사용
- 갱신 행렬 실행기는 GitHub 실행기 밖의 실행을 거부하므로 미사용

## 결과

| 항목 | 장소 | 결과 | 아직 증명하지 못한 것 |
| --- | --- | --- | --- |
| OV170-312 | 실제 설치 | 통과 | 없음. 선행 항목 OV170-310 대기 |
| OV170-330 | 실제 설치, 격리 | 통과 | macOS |
| OV170-304 | 격리 | 통과 | 평소 세션의 에이전트가 두 옵션을 스스로 고르는지 |
| OV170-306 | 격리 | 통과 | 실제 Claude Code·Codex·Antigravity 화면의 안내 |
| OV170-346 | 격리 | 통과 | 실제 프로젝트의 일반 맞추기 |
| OV170-088 | 실제 `doctor`, 격리 갱신 | 일부 통과 | 실제 설치를 바꾸는 갱신의 종료 번호, 맥 |
| OV170-217 | 격리 | 영어 통과, 한국어 실패 | 한국어 사용자의 직접 설치 갱신 |
| OV170-336 | 격리 | 설정 단계 통과, 프로그램 교체 단계 실패 | 겹친 교체의 안전한 처리 |
| OV170-345 | 없음 | 미실행 | 모니터를 켠 갱신 전체 |

## OV170-312: 1등급 모델 거부

실제 설치와 서명된 모델 표 2.0.3(`verified`) 사용. 명령은 `hive roster models --session-model <모델>`.

| 호스트와 모델 | 역할 | 종료 번호 |
| --- | --- | ---: |
| Claude `claude-fable-5-2`, Codex `gpt-6.3-astra`, Antigravity `gemini-4-carbon` | `worker`, `advisor` | 모두 1 |
| Claude `claude-fable-5-2[1m]` | `worker` | 1 |
| Claude `claude-fable-5-2` | `orchestrator` | 0 |
| Claude `claude-fable-5-2`, `--pre-stable-review` | `advisor` | 0 |
| Claude `claude-opus-5-6`(2등급) | `worker` | 0 |

거부 코드는 모두 `hive.model-inherit-top-tier`이며 대신 쓸 2등급 모델 표시.

## OV170-330: 확인 못 한 앱의 종료 번호

- 실제 설치, 세 앱 모두 보이는 상태: 종료 0, `hive.user-install-multi-host-valid`
- 실제 설치, 이 명령 하나에서만 Antigravity 프로그램을 PATH에서 숨긴 상태: 종료 5, `hive.user-install-multi-host-unverified`, `antigravity: unverified`, 이유 `host-program-missing`, 다음 행동은 재설치 뒤 `hive update` 하나. Claude와 Codex는 `valid`. 바뀐 설치 파일 0개
- 격리, 앱을 하나씩 뺀 세 경우: 모두 종료 5와 그 앱의 이름·이유. 바뀐 파일 0개
- 격리, 600초 동안 답하지 않는 앱: 종료 5, `host-not-answering`
- 적합성 시험 `UncheckedHostIsNoSuccess` 2개: 공개된 33번 실행 파일로 3회 통과

## OV170-304: 질문에서 기다리지 않는 갱신

- Claude Code 작업자 세션이 Windows 가짜 터미널에서 실행, 입력 없음
- `hive update --channel test --non-interactive --confirm`: 24.9초 만에 종료 0. 세 앱 모두 33번, 전역 지침의 사용자 줄 유지
- 대조 `hive update --channel test --confirm`: 백업 폴더 질문에서 60초 동안 출력 없이 대기. 강제 종료
- 한계: 지시받은 명령의 확인이며, 사용자가 "갱신해 줘"라고만 한 세션은 미확인

## OV170-306: 끝나지 않은 갱신의 표시

위 대조 실행을 질문에서 강제 종료한 폴더 사용.

- `hive doctor`: 종료 0, `hive.doctor-update-unfinished`, `unfinished_update`에 Codex와 Claude의 옛 버전과 지금 버전. 바뀐 파일 0개
- 다음 세션 시작 명령: 남은 갱신을 스스로 끝내므로 안내 없음([OV170-299](OV170-299.md)의 동작)
- 다른 명령이 설정 잠금을 쥔 동안의 세션 시작 명령: 갱신 미완료 안내와 마무리 명령 표시. 두 번 모두 동일, 약 10초 소요
- 에이전트용 갱신 명령으로 마무리한 뒤: `unfinished_update` 빈 목록, 안내 0건
- 진행 문구 두 줄: 새 버전 설치 직전과 백업 질문의 답 직후에 각각 표시

## OV170-346: 사용자 수정이 있는 프로젝트

지침 하나 수정, `AGENTS.md`에 줄 추가, 지침 하나 삭제 뒤 32번에서 33번으로 갱신한 일회용 Claude 프로젝트.

- `hive doctor`와 세션 시작: 갱신 전, 갱신 뒤, 맞춘 뒤 모두 멈춤 알림 0건
- `hive project sync`: 종료 0, `hive.project-synced`. 수정한 두 파일의 바이트와 삭제 상태 유지. 커밋 뒤 다시 실행하면 `hive.project-sync-current`
- 맞추기로 바뀐 파일은 `.hive/project.lock` 하나. Hive 지침의 내용까지 바뀌는 판올림은 증명 범위 밖
- 작은 결함: 아래 결함 3

## OV170-088: Windows 갱신의 종료 번호와 `hive doctor`

- 실제 설치의 `hive doctor`: 종료 0, `hive.doctor-complete`, 상태 `success`. 공개 빌드, 터미널의 Codex 0.179.0, Claude Code 2.1.358, Antigravity 1.6.4는 필요한 버전 충족. 데스크톱 앱과 IDE의 버전은 읽는 방법이 없어 미확인으로 표시
- 격리 갱신(32번에서 33번): 종료 0, `hive doctor` 종료 0, 대기 중인 앱·끝나지 않은 갱신·망가진 기록·멈춘 프로젝트 0건
- 실제 설치를 33번으로 바꾼 갱신의 종료 번호: 기록이 없어 확인 불가. 34번 설치 때 기록 필요

## OV170-217: `npx` 구제와 직접 설치 정리

[#521](https://github.com/gvm1229/aigent-hive/issues/521)의 순서. PATH의 첫 `hive`는 직접 설치한 32번.

| 단계 | 영어 설정, 옛 `hive.exe` 실행 중 | 영어 설정, 실행 중 아님 | 한국어 설정(3회) |
| --- | --- | --- | --- |
| `npx -y aigent-hive@0.17.0-test.33 update --channel test --confirm` | 종료 0 | 종료 0 | 종료 2, 32번 그대로 |
| 직접 설치 교체, npm 전역 설치 생성 없음 | 통과 | 통과 | 교체 실패 |
| 실행 중인 옛 프로그램 유지, 옛 파일 보관 | 통과 | 해당 없음 | 해당 없음 |
| 다음 직접 설치 `hive update`에서 옛 파일 정리 | 통과, 남은 옛 파일 0개 | 통과 | 종료 2 |

- npm 설치의 구제: `--channel test`를 붙이면 종료 0과 33번
- `--channel` 없이 `npx -y aigent-hive@test update --confirm`: 안정 채널의 0.16.1로 내려가고 종료 2. 시험판만의 상황이며 `--channel test`로 다시 실행해 복구. 정식판 구제 명령에는 해당 없음

## OV170-336: 겹친 실행

- 적합성 시험 `ConcurrentInstalls` 3개(첫 설치 셋, 갱신 둘과 설치와 세션 시작, 강제 종료 뒤 설치 둘): 공개된 33번 실행 파일로 3회 통과
- 처음 실행의 실패는 시험용 앱 대역이 언제나 `0.17.0`으로 답한 탓. 공개판 플러그인의 버전은 `0.17.0-test.33`이라 갱신 행렬의 대역으로 교체. 저장소 파일 변경 없음
- npm 다운로드부터 겹친 전체 갱신. 세션 시작·`doctor`·`--validate`를 계속 함께 실행

| 두 번째 갱신의 시작 | 실행 | 실패한 갱신 |
| --- | ---: | --- |
| 동시 | 2회 | 1회에서 하나(종료 2) |
| 1초 뒤 | 1회 | 하나(종료 2) |
| 4초 뒤 | 1회 | 하나(종료 1) |
| 8초 뒤 | 2회 | 없음 |
| 14초 뒤 | 1회 | 없음 |
| 셋을 1초 간격으로 | 1회 | 둘(종료 2와 5) |

- 여덟 번 모두 마지막 상태는 정상: 세 앱 33번, `--validate` 종료 0, 남은 잠금과 거래 기록 0개, 사용자 줄 유지, 한 번 더 실행한 갱신 종료 0

## OV170-345: 미실행

모니터를 켜면 Windows 작업 스케줄러에 예약 작업 등록. 작업 스케줄러는 계정 전체가 함께 쓰는 곳이라 임시 폴더로 격리 불가. 실제 설치의 모니터 변경은 이 확인의 범위 밖. 34번 설치 때 갱신 종료 번호와 `monitoring_verified` 확인 필요.

## 찾은 결함

### 1. 한국어 사용자는 직접 설치의 갱신 불가

- 명령: 한국어 설정에서 직접 설치한 Windows의 `hive update --channel test --non-interactive --confirm`, 또는 위 `npx` 구제
- 기대: 종료 0과 새 버전. 실제: 종료 2, "Direct install owner rejected the exact update", 옛 버전 유지, 다음 행동은 `--help` 안내와 도움말 링크
- 원인: `scripts/install.ps1`의 `Test-HiveVersionOutput`은 새 프로그램의 `--version`에서 영어 `(released …)`만 인정. 한국어 설정의 출력은 `(출시 …)`라 "signed binary version differs from requested release"로 중단
- 대조: 언어만 영어로 바꾼 같은 실행은 두 번 모두 통과
- 놓친 이유: 갱신 행렬의 설정 답(`run_cell.py`의 `user_answers`)이 영어 고정
- 범위: `scripts/install.sh`도 같은 영어 문구로 비교하므로 macOS와 Linux도 같은 문제로 추정. 실행 확인은 없음. npm 설치는 영향 없음

### 2. 프로그램 교체 단계가 겹치면 갱신 하나가 실패

- 명령: 같은 npm 설치에서 `hive update` 둘을 약 5초 안에 시작
- 기대: 뒤에 온 갱신이 기다린 뒤 종료 0. 실제: 하나가 종료 1, 2, 5 가운데 하나로 실패
- 문구: "cannot start the activated update completion", "Npm install owner rejected the exact update", "the native @aigent-hive/win32-x64 package is missing; reinstall aigent-hive"
- 원인: 설정 잠금은 새 프로그램 설치 뒤의 마무리부터 적용. 그 앞의 `npm install -g`에는 차례를 정하는 잠금 없음
- 함께 보인 증상: 교체되는 몇 초 동안 다른 Hive 명령과 세션 시작이 종료 5와 "reinstall aigent-hive"로 실패. 재설치가 필요 없는 상태의 잘못된 안내. 갱신 중의 `--validate`는 "user installation drift detected"와 종료 5
- 영향: 다시 실행하면 정상. 데이터 손실 0건

### 3. 사용자가 지운 Hive 파일이 있으면 `hive project sync --check`가 계속 실패

- 기대: 지운 상태를 사용자 수정으로 인정하는 [OV170-346](OV170-346.md)의 판정대로 종료 0. 실제: 맞추기는 성공하지만 `--check`는 매번 종료 5, "Hive-managed file … is missing", 다음 행동 없음
- 파일을 되돌리면 종료 0

### 4. 안내 문구의 작은 불일치

- 직접 설치를 바꾸는 `npx` 구제의 확인 화면이 설치 소유자를 `npm`, 할 일을 `npm install -g`로 표시. 실제 동작은 직접 설치의 교체
- 옮겨진 뒤 없는 파일인 `.hive/config/project-overrides.json`을 커밋하라는 `hive project sync`의 안내. 실제 기록 위치는 `.hive/project.lock`
