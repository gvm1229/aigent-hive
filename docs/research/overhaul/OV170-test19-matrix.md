# 0.17.0-test.19 게시와 대표 칸 갱신 행렬, OV170-103 확인

- 기준일: 2026-12-15–16, 실행: Claude Code 작업 세션(`test19-matrix`), 이 PC Windows 11과 GitHub Actions 호스트 실행기
- 근거 계획: [OV170-103](OV170-103.md), [OV170-089 10장](OV170-089.md#10-대표-칸-행렬로-변경2026-12-15)

## 1. test.19 게시

- 시험 의도 PR #276(`b83c43ed2`): 완료 항목 8개 추가(OV170-077, 101, 102, 104–108), 제품 지문 `sha256:aeb8f078…0d8b`, 출시 기록 SCOPE-61·62
- 첫 후보 run 49556134777(`b83c43ed2`) 성공. 그 Windows 꾸러미로 실제 PC 영수증(`docs/releases/local-client/0.17.0-test.19.json`, PR #280)
  - 새 설치 통과, Claude·Codex·Antigravity 통과. test.18에서 갱신은 통과로 기록됐지만 결과 안에서 Antigravity `unverified`("unsupported native registration shape"). 이 문구가 아래 결함의 첫 신호
  - Claude 새 세션 확인: 미확인. 이유: 이 작업 세션에서 새 Claude Code 세션 열기 불가
- 영수증 PR #280은 develop의 #279(승인 문구 기준 목록 누락, #281로 수정)와 실행기 일시 문제(`npm --version` 90초 초과)로 두 번 다시 검사한 뒤 병합
- 두 번째 후보 run 49596136389(`b5a3cc1e0`, 영수증 포함): macOS arm64가 실행 서버를 못 받아 두 번 취소, 20분 뒤 세 번째에 성공
- 게시 run 49611236163 성공. 확인: npm `test` = `0.17.0-test.19`(꾸러미 6개 모두), `latest` = `0.16.1` 그대로, GitHub 시험판 `v0.17.0-test.19`(`b5a3cc1e0`)

## 2. 대표 칸 행렬(run 49613022004, 범위 `test-release`)

- 요청 브랜치 `test/update-matrix-run/t19-public`, 직전 시험판 `0.17.0-test.18` 포함
- 판정: **실패**. 끝난 12작업 모두 실패, 통과 0. macOS 0.10.1·0.11.0·0.16.1 세 작업은 실행 서버를 못 받아 취소(실행 안 됨)

| 운영체제 | 옛 버전 | 통과 | 실패 | 해당 없음 |
| --- | --- | --- | --- | --- |
| linux | 0.10.1 | 0 | 11 | 3 |
| linux | 0.11.0 | 0 | 11 | 3 |
| linux | 0.13.1 | 0 | 11 | 3 |
| linux | 0.16.1 | 0 | 13 | 1 |
| linux | 0.17.0-test.18 | 0 | 5 | 0 |
| macos | 0.13.1 | 0 | 11 | 3 |
| macos | 0.17.0-test.18 | 0 | 5 | 0 |
| windows | 0.10.1 | 0 | 12 | 2 |
| windows | 0.11.0 | 0 | 12 | 2 |
| windows | 0.13.1 | 0 | 12 | 2 |
| windows | 0.16.1 | 0 | 14 | 0 |
| windows | 0.17.0-test.18 | 0 | 5 | 0 |

- 실패 122실행 중 52실행의 기록 꼬리에 "unsupported native registration shape". 나머지도 같은 모양(갱신 종료 2·3, 프로젝트 답·첫 실행 표시 미완료)으로, 행렬의 선택 호스트는 Antigravity(대역 `agy-stub.py`)
- 원인과 수정: [OV170-110](OV170-110.md). test.20에서 다시 실행

## 3. 이 PC 추가 칸(Windows 11, 격리 사용자 폴더, 실제 옛 실행 파일)

- 방법: `scripts/update-matrix/run_cell.py`의 준비·판정을 그대로 쓰는 로컬 실행기(작업 세션 임시 폴더). HOME·APPDATA·npm 접두 경로를 모두 격리 폴더로 돌림. 실제 사용자 설정 변경 없음
- 0.13.1 대화형 넘김(`--confirm` 없음, ConPTY 실제 콘솔): **실패**. 승인 질문에 `y`, 그 뒤 자식이 사용량 보호 질문을 콘솔에 띄우고 곧 "binary update completed, but the authenticated user projection refresh failed"로 종료 2. 남은 미완료 표시: `hive.setup-input-pending`/`resume`
- 0.11.0 미등록 부모(`--confirm`, 입력 닫음): **실패**. 종료 2, 사용자 보고와 같은 문구. 미완료 표시 `hive.update-input-pending`/`resume`. 같은 사용자 폴더에서 자식을 0.11.0과 같은 인자로 다시 부르면 `conflict`/`hive.user-install-conflict`("unsupported native registration shape")
- 둘 다 정상 갱신 시험이라 "성공"만 합격

## 4. 링크 안내 실패 시험(test.19, 격리 폴더, 의도적 실패)

| 경우 | 결과 코드 | 링크 단계 | 판정 |
| --- | --- | --- | --- |
| 터미널도 `--confirm`도 없는 `hive update` | `hive.update-needs-input` | `#settings-missing`(설정이 아직 없음) | **실패**: 원인은 승인 없음. 맞는 안내는 "터미널에서 다시 실행"(`#unfinished`의 안내) |
| 사용자 설정 없이 `hive update --confirm` | `hive.update-input-pending` | `#unfinished` | 통과: 그 단계가 `hive setup --scope user --resume` 안내 |
| 0.11.0 상태에서 자식 직접 호출(Antigravity 충돌) | `hive.user-install-conflict` | `#conflict` | 통과: 충돌 단계 |

- 사람용 출력은 `Help: <주소>` 한 줄, JSON은 `data.help_url`·`help_fallback_url`. 0.11.0 부모 화면에는 링크가 보이지 않음(0.11.0이 자식 출력을 삼킴, OV170-103 2장 묶음 C 예상과 일치)
- 후속: `update_help/codes.json`의 `hive.update-needs-input` 대응 단계 수정. 사이트 사본(`aigent-hive-website` `content/update-help-codes.json`)과 함께 바꿔야 함

## 5. test.20 준비(2026-12-16, 수정 PR #283 병합 뒤)

- 후보 run 49630754333(`7f68b4029`) 성공. 실제 PC 영수증(PR #284): 새 설치·세 호스트·test.19에서 갱신 모두 통과, 미확인 호스트 없음
- PR #284 병합 대기: macOS 작업 두 개가 실행 서버를 받지 못해 세 번 취소(대기 20분, 단계 0). 나머지 검사 통과
- 후보 직접 확인(이 PC, Windows 11, 격리 폴더): 행렬 준비로 만든 실제 0.11.0·0.13.1 상태에서 후보 실행 파일로 `update --scope user --hosts antigravity --apply` 실행. 둘 다 `success`/`hive.user-update-complete`. 범위: 자식 갱신만. 옛 갱신 프로그램의 넘김·npm 설치·최종 판정은 범위 밖
- 후보로 추가 칸 실행 시도: 무효. 0.11.0·0.13.1 갱신 프로그램이 로컬 npm 저장소(Verdaccio)를 쓰지 않고 공개 npm에서 버전을 찾아 `0.17.0-test.19` 선택. 결과: 후보 설치 0회. 이 경로는 공개 test.20으로만 확인 가능(행렬의 Verdaccio 경로가 npm이 버전을 정하는 경로로만 한정된 이유와 동일)

## 6. test.20 대표 칸 행렬(run 49675025731, 범위 `test-release`)

- 판정: **실패**. 62실행 통과, 49실행 실패, 16실행 해당 없음. macOS 0.10.1·0.11.0·0.13.1·0.16.1 네 작업은 실행 서버를 못 받아 실행 안 됨. Antigravity "unsupported native registration shape"는 모든 칸에서 사라짐(OV170-110 수정 확인)
- 실패 원인 넷은 Hive 결함([OV170-113·114·115·117](OV170-113-117.md), PR #288), 나머지는 검사 스크립트의 잘못된 판정([OV170-116](OV170-116.md), PR #295)
- 이 PC 추가 칸(npm test.20): 0.13.1 대화형 **통과**(앞선 실패는 칸 스크립트가 질문 하나에 답을 여러 번 보낸 탓), 0.11.0 미등록 부모 **실패**(OV170-113)

## 7. test.21 게시와 대표 칸 행렬(2026-12-16)

- 의도 PR #296 뒤 develop 제품 파일이 세 번 바뀜(#298, #294, #302). 첫 다시 빌드 run 49749576228은 자동 관문에서 거절, 아무것도 게시 안 됨. 의도 PR #303(제품 지문 `sha256:144e854c…3b21`, OV170-109·184 추가)로 다시 맞춤
- 후보 run 49774921349 성공(macOS arm64 실행 서버 취소 1번 뒤 다시 실행). 실제 PC 영수증 PR #309(이 PC, Windows 11): 새 설치·세 호스트·test.20에서 갱신·사용량 감시 통과, Claude 새 세션 확인은 미확인(이 작업 세션에서 새 세션 열기 불가)
- PR #309 CI의 Linux 계약 시험 하나가 제한 시간 10초 초과(`test_setup_does_not_read_or_write_project_or_host_global_namespaces`). 기록 파일만 바뀐 PR이고 같은 제품의 #303에서 통과해 일시 실패로 보고 다시 실행, 통과
- 다시 빌드 run 49790868560, 게시 run 49795215433 성공. 확인: npm `test` = `0.17.0-test.21`, `latest` = `0.16.1` 그대로
- 행렬 run 49796492238(요청 브랜치 `test/update-matrix-run/t21-public`, 직전 시험판 `0.17.0-test.20`): 판정 **실패**. 193실행 중 통과 154, 실패 13, 해당 없음 26. macOS 다섯 작업 모두 실행(실행 서버 취소 없음)

| 운영체제 | 옛 버전 | 통과 | 실패 | 해당 없음 |
| --- | --- | --- | --- | --- |
| linux | 0.10.1 | 10 | 1 | 3 |
| linux | 0.11.0 | 9 | 2 | 3 |
| linux | 0.13.1 | 11 | 0 | 3 |
| linux | 0.16.1 | 13 | 0 | 1 |
| linux | 0.17.0-test.20 | 5 | 0 | 0 |
| macos | 0.10.1 | 9 | 2 | 3 |
| macos | 0.11.0 | 9 | 2 | 3 |
| macos | 0.13.1 | 10 | 1 | 3 |
| macos | 0.16.1 | 12 | 1 | 1 |
| macos | 0.17.0-test.20 | 5 | 0 | 0 |
| windows | 0.10.1 | 11 | 1 | 2 |
| windows | 0.11.0 | 11 | 1 | 2 |
| windows | 0.13.1 | 12 | 0 | 2 |
| windows | 0.16.1 | 14 | 0 | 0 |
| windows | 0.17.0-test.20 | 3 | 2 | 0 |

- 남은 실패 네 갈래(진단 전, 기록 꼬리만 근거):
  - `crash-leftovers`(7칸: linux 0.11.0, macOS 네 버전, Windows 0.10.1·0.11.0): 갱신 도중 끊긴 흔적이 있는 상태에서 종료 5 또는 2. 문구는 셋. "retained user installation claim omitted prior bytes at …/skills/run-checkpoint/agents/.hive-user-claim-…/claimed.bin"(linux 0.11.0), "unresolved Forward host transition AntigravityPluginRefreshed cannot be attributed during recovery"(macOS 0.16.1, 프로그램 교체 전), "installed Hive projection is missing: …/skills/project-setup/SKILL.md"(Windows 0.10.1, 옛 갱신 프로그램이 거절)
  - `host-removed`(linux 0.10.1·0.11.0, macOS 0.10.1·0.11.0): 옛 부모가 "binary update completed, but the authenticated user projection refresh failed: activated Hive user projection --apply command did not report success"로 종료 2
  - Windows `0.17.0-test.20` 직접 설치 갱신과 `npx` 구조 경로: "Direct install owner rejected the exact update"(`install.ps1 -Version 0.17.0 -PackageVersion 0.17.0-test.21`), 프로그램 교체 미확인, 종료 2. Linux·macOS 같은 칸은 통과
  - 위 실패 칸의 "project answer not carried unchanged"·첫 실행 표시 없음은 갱신 실패를 따라온 결과로 보임(따로 확인 안 함)
- 이 PC 추가 칸(npm test.21, Windows 11, 격리 사용자 폴더, 실제 실행): 0.13.1 대화형 **통과**, 0.11.0 미등록 부모 **통과**. 둘 다 설치된 꾸러미 `0.17.0-test.21`, 위반 없음
- 증명 범위: 대표 칸 15작업 중 6작업은 실패 없음(Linux 0.13.1·0.16.1·test.20, macOS test.20, Windows 0.13.1·0.16.1), 이 PC 두 칸 통과. 미증명: 위 네 갈래의 원인, 실제 사용자 갱신
