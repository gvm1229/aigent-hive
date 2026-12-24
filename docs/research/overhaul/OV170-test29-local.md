# OV170 test.29 게시와 이 PC 설치

- 기준일: 2026-12-24, 실행 장소: local(Windows 11, Claude Code)과 GitHub Actions, 대상: `0.17.0-test.29`
- 결과: 공개 완료, 이 PC 설치 완료, macOS 확인 통과
- 정식판 관련 작업(안정 태그, `main` 병합, `latest` 게시) 없음

## 게시

| 단계 | 실행 | 결과 |
| --- | --- | --- |
| 시험 의도와 제품 지문 | PR #634, 다시 맞춤 PR #640 | 커밋 `1a6859629`, 제품 지문 `sha256:52d38af8…3f81` |
| `develop` 전체 시험 | [51582638031](https://github.com/gvm1229/aigent-hive/actions/runs/51582638031) | 1차 실패(`test_setup_connection_loss`, OV170-303), 2차 통과 |
| 후보 빌드 | [51587373288](https://github.com/gvm1229/aigent-hive/actions/runs/51587373288) | 통과. Windows 후보 확인: 새 설치·28번에서 갱신·Claude·Codex 통과, Antigravity는 실행기에 없어 미확인 |
| 게시 | [51592879161](https://github.com/gvm1229/aigent-hive/actions/runs/51592879161) | 통과. npm 꾸러미 6개의 `test`는 `0.17.0-test.29`, `latest`는 `0.16.1` 그대로 |

- 첫 후보 실행 51577361146(`02748ad7d`)은 거부. 확인 스크립트가 28번 설치에도 새 설정 이름을 사용한 결함, PR #640에서 수정
- 후보 빌드는 `develop`의 맨 끝 커밋만 허용. 전체 시험부터 후보의 `npm umbrella` 작업 시작까지 `develop` 병합 중지 필요

## 공개 수용

- 실행 [51599839632](https://github.com/gvm1229/aigent-hive/actions/runs/51599839632): Windows x64·Linux x64·macOS arm64 전 단계 통과. macOS는 실행기 미배정으로 두 번 취소된 뒤 3차에 통과
- 앞선 실패 원인 두 가지, 모두 시험이 옛 내용 기준. 수정은 PR #646
  - 0.17.0 전 판에서 터미널로 갱신할 때 한 번 나오는 백업 폴더 질문(OV170-189)에 답하지 않음(51594915866, 10분 시간 초과)
  - 쉬운 설명 지침의 바뀐 영어 문구를 옛 문구로 검사(51599015253)

## 갱신 행렬

실행 [51597086383](https://github.com/gvm1229/aigent-hive/actions/runs/51597086383), 범위 `test-release`, 6차 시도까지의 결과(2026-12-25). PR #611의 판정 수정 `9540f0677`을 요청 브랜치에 포함

| 시작 버전 | Linux | Windows | macOS |
| --- | --- | --- | --- |
| 0.10.1 | 통과 | 통과 | 통과 |
| 0.11.0 | 통과 | 통과 | 통과 |
| 0.13.1 | 통과 | 1차 1칸 실패, 2차 통과 | 6차 통과 |
| 0.16.1 | 통과 | 통과 | 2차 통과 |
| 0.17.0-test.28 | 1칸 실패 | 1칸 실패 | 1칸 실패 |

- 옛 정식판 12작업(4개 버전 × 세 운영체제) 모두 통과. 전체 판정은 28번 칸 때문에 실패
- macOS 0.13.1: 25실행 중 통과 19, 해당 없음 6. 앞선 취소는 모두 실행기 미배정
- Windows 0.13.1의 1차 실패 칸 `old-update.direct.crash-leftovers`: 28번 행렬과 같은 칸. 공개된 옛 갱신기의 동작으로 이미 분류(PR #611)
- 28번의 `npm-first-run.npm.clean`: 이미 알려진 OV170-299. `hive update`와 `npx` 경로는 통과

## 갱신 중 질문의 동작

공개된 npm 꾸러미, Linux(WSL Ubuntu 24.04)의 임시 폴더. Windows와 macOS는 이 방법으로 미확인

| 경우 | 0.16.1 → 29의 백업 폴더 질문 | 29번에서 다시 갱신할 때의 호스트 질문(OV170-248) |
| --- | --- | --- |
| 터미널 아님, `--confirm`(닫힌 입력, 열린 채 조용한 입력) | 질문 없음, 종료 0 | 질문 없음, 종료 0 |
| 터미널, Enter만 | 종료 0 | 종료 0 |
| 터미널, 답 없음 | 약 5분까지 계속 대기 | 30초까지 계속 대기 |
| 터미널, `--non-interactive --confirm` | 질문 없음, 종료 0 | 질문 없음, 종료 0 |

- 터미널 밖에서 `--confirm` 생략: 종료 2, 설치 없음
- 대기 중 Ctrl+C 뒤 `hive update --confirm`(터미널 아님): 갱신 완료
- 남은 위험: 터미널에서는 `--confirm`이 있어도 두 질문 표시. 가상 터미널에서 실행한 AI 에이전트가 답하지 않으면 계속 대기

## 이 PC 설치

- 백업: `F:\hive-backups\2026-12-24-pre-test29`. 17,763개 중 17,762개 SHA-256 일치. 나머지 하나는 감시기가 잡고 있는 빈 잠금 파일
- 명령: `hive update --channel test`(실제 Windows 터미널, 2026-12-24 23:13 KST). 종료 0, 141초(답을 기다린 시간 포함), 변경 파일 116개
- 질문과 답
  1. `진행할까요? [y/N]`(28번 → 29번): `y`
  2. 백업 폴더: Enter(기본 위치 `hive-backups`)
- 답한 뒤 약 1분 30초 동안 화면 출력 없음. 그동안 작업 계속 진행

| 확인 | 결과 |
| --- | --- |
| `hive --version` / `hive doctor` | `v0.17.0-test #29` / 종료 0 |
| `user-setup.yml` | 2판 → 3판, `usage_guard` → `usage_monitor`, `stop_remaining_percent` → `threshold_remaining_percent`. 기준 20%, 도구별 20%, Discord 채널 번호 유지 |
| `user-active-skills.yml`, `user-projection.json` | 29번 내용으로 갱신 |
| 감시기 교체 | 옛 PID 20904 종료, 새 PID 71968 실행, 예약 작업 이름 그대로, `healthy`, `monitoring_verified: true`(28번은 `false`) |
| Claude 플러그인 | 등록 판 `0.17.0-test.29` |
| Codex 플러그인 | 판 표시는 제품 판 `0.17.0`, 파일 122개가 29번 사본과 일치 |
| Antigravity 플러그인 | `0.17.0-test.29` |
| 전역 지침 세 파일 | Hive 표시 블록 밖의 글 그대로 |
| `~/.claude/settings.json` | 값 그대로. `disableAllHooks` 줄의 위치만 이동 |
| 지식 | 1,265개 파일 모두 바이트 그대로, 검사 통과 |

- 측정 폴더: 설치 때 `usage-guard`(새 값, 파일 8개)와 `usage-readings`가 함께 존재. 29번은 `usage-guard` 삭제, 같은 이름의 파일은 `usage-readings` 쪽 유지. 결과: 22:24의 Claude 값 손실, 21:00 값 표시. 다음 Claude 세션의 새 값으로 교체 예정
- 설치 뒤 `hive usage show --host claude`는 값 없음. 복원한 28번에서도 같은 결과

### 실제 사용자의 갱신을 대표하는 범위

- 포함: 오래 쓴 Windows 11 설치, 실제 지식과 Discord 설정, 세 호스트, 실행 중인 감시기의 교체, 터미널 갱신
- 제외: macOS·Linux, 0.16.1 이하에서의 갱신(수용 검사와 행렬 담당), 설정이 직전에 한 번 복원된 상태라는 차이

## 설치 전 사고

- 2026-12-24 21:02 KST, 백업 전에 공개 전 29번이 이 PC의 실제 설정을 새 형식으로 변경. 28번 감시기(PID 51504)가 설정을 읽지 못해 종료
- 원인: 작업자가 `qualify-real-host-clients.py`를 이 PC에서 실행. 스크립트의 감시기 확인이 후보를 실제 사용자 폴더에서도 실행하는 줄을 읽기 전용으로 오판. PR #640에서 그 부분 삭제
- 복구: 유지관리자 승인 뒤 `F:\hive-backups\2026-12-24-pre-restore-to-test28` 백업, `hive storage backup restore`로 세 파일 복원(원본과 바이트 일치), 기존 예약 작업 실행으로 28번 감시기 재시작
- 사고 직전 감시기: 관측 5,268회, 연속 실패 0, 마지막 성공 21:02:10 KST. 24시간 측정은 그 전에 유지관리자 결정으로 종료([#484](https://github.com/gvm1229/aigent-hive/issues/484))
- 설치 직전 28번 감시기(PID 20904): 관측 5,673회, 연속 실패 0, 마지막 `resumed_at` 22:14:46 KST

## 열린 확인

- 격리 macOS 확인(설치·옛 판 갱신·제거) [51602904022](https://github.com/gvm1229/aigent-hive/actions/runs/51602904022): `v0.17.0-test.29` 커밋에서 통과
- 새 Claude·Codex·Antigravity 세션의 화면과 Discord 전송: [설치 뒤 실제 확인](OV170-test29-session-checks.md)
- 후속 후보: 두 측정 폴더가 함께 있을 때 새 값이 버려지는 동작, 터미널에서 `--confirm`에도 남는 질문
