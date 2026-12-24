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
- 0.13.1 대화형 넘김(`--confirm` 없음, ConPTY 실제 콘솔): **실패**. 승인 질문에 `y`, 그 뒤 자식이 사용량 모니터 질문을 콘솔에 띄우고 곧 "binary update completed, but the authenticated user projection refresh failed"로 종료 2. 남은 미완료 표시: `hive.setup-input-pending`/`resume`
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
- 수정(2026-12-17): CLI 정본 `update_help/codes.json`에서 `hive.update-needs-input`을 `unfinished`로 바꾸고 단위 시험 추가. 사이트 사본 `content/update-help-codes.json`도 같은 한 줄 변경([gvm1229/aigent-hive-website#1](https://github.com/gvm1229/aigent-hive-website/pull/1), 병합·배포 전)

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

## 8. test.21 남은 실패 진단과 수정(OV170-089, 2026-12-16)

행렬 run 49796492238의 실패 13실행을 영수증과 작업 기록으로 진단. 갈래마다 원인·고친 곳·증명 범위.

- **Windows `0.17.0-test.20` 직접 설치(2실행)**: 제품 결함. `install.ps1`의 기존 설치 확인(`Assert-ExistingDirectInstall`)이 옛 `hive.exe --version` 출력을 호출한 쪽 콘솔 문자표(CP437)로 읽는 문제. 시험판 버전 줄의 가운데 점(U+00B7)이 깨져 자기 설치를 "direct installer 소유 아님"으로 거절. 정식판 버전 줄에는 가운데 점이 없어 0.10.1~0.16.1 직접 설치는 통과. test.20 갱신기와 `npx` 구조 경로가 같은 설치기를 부르므로 두 칸 모두 실패. 수정: 그 호출만 UTF-8로 읽고 원래 문자표 복원, 종료 코드 0 아니면 거절(PR #314). 이 PC(Windows 11)의 PowerShell 5.1·7에서 CP437 호출 시험이 고치기 전 실패, 고친 뒤 통과
- **`host-removed` Linux·macOS 0.10.1·0.11.0(4실행)**: 제품 결함. Linux·macOS의 갱신 다리(bridge)는 0.13.1 계열 부모만 증명하므로 0.10.1·0.11.0 갱신기는 새 프로그램의 `update --scope user --hosts antigravity --apply`를 직접 부르는 구조. 호스트 프로그램(`agy`)이 없으면 이 명령이 종료 4("agy executable is unavailable")로 끝나 옛 갱신기가 실패. WSL Ubuntu 24.04에서 npm test.21로 재현. Windows는 다리가 모든 공개 부모를 증명해 setup 경로(없는 호스트를 보류로 기록)로 끝나서 통과. 수정: 전에 설치한 적 있는 호스트의 프로그램이 없으면 그 호스트는 바꾸지 않고 보류 기록(`pending-host-refresh.json`, Antigravity 옛 사본은 치움)·미확인 보고, 나머지만 갱신. 설치한 적 없는 호스트는 그대로 실패(PR #317)
- **`crash-leftovers` 중 새 프로그램이 멈춘 4실행(Linux 0.11.0, macOS 0.10.1·0.11.0, Windows 0.11.0)**: 제품 결함. 파일 교체 절차는 claim 폴더를 만든 뒤 기존 파일을 `claimed.bin`으로 옮기고, 끝나면 `claimed.bin`을 지운 뒤 폴더를 지움. 그 사이에서 옛 버전 setup이 강제 종료되면 빈 claim 폴더만 남고, 복구가 `claimed.bin`을 요구해 "retained user installation claim omitted prior bytes"로 종료 5. 수정: 대상 파일이 기록된 이전 바이트·설치 바이트·끝난 삭제(없음) 중 하나일 때만 빈 폴더를 지우고, 이전 바이트는 지문 확인한 백업 사본에서 되돌림. 다른 바이트면 그대로 충돌(PR #317)
- **`crash-leftovers` 중 옛 갱신기가 멈춘 3실행(Windows 0.10.1, macOS 0.13.1·0.16.1)**: 검사 스크립트 기준 보완. 옛 갱신기 자신이 끊긴 설정 흔적을 보고 새 프로그램을 받기 전에 거절("installed Hive projection is missing", 0.16.1의 "unresolved Forward host transition AntigravityPluginRefreshed cannot be attributed during recovery"). 두 번 시도 뒤에도 옛 프로그램 그대로. 공개된 옛 코드는 고칠 수 없으므로 이미 있는 설계상 막힘(묶음 A, 묶음 D 진행 기록 변조)과 같게 다룸: 사용자 바이트 보존 확인 뒤 구조 명령(`npx -y aigent-hive@<태그> update --confirm`)이 합격 기준 전체를 통과해야 함. 후보가 설치된 뒤의 실패는 그대로 실패(PR #316)
- **"project answer not carried unchanged"·첫 실행 표시 없음**: 따로 고칠 결함 없음. 11실행 모두 갱신 종료 코드가 0이 아닌 칸에서만 나옴(종료 0 칸에는 없음). 프로젝트 답 이동과 `.done` 표시는 갱신이 성공한 뒤에만 실행되므로 위 실패를 따라온 결과
- 증명 범위: 이 PC(Windows 11)에서 새 단위 시험·관련 Rust 시험 566개·행렬 스크립트 시험 39개 통과, PowerShell 5.1·7 설치기 시험 실행. 미증명: Linux·macOS 실제 행렬 칸과 옛 부모를 거친 끝까지 실행(다음 시험판 게시 뒤 행렬로 확인), 0.16.1 회복 흔적을 새 프로그램이 구조 명령에서 푸는지

## 9. test.22 게시와 대표 칸 행렬(2026-12-17)

test.21 행렬 수정 PR #314(Windows `install.ps1` UTF-8 버전 읽기)·#316(옛 갱신기가 스스로를 막는 문제 처리)·#317(없는 호스트 보류·빈 claim 폴더 정리)의 실제 칸 확인용 게시

- 의도 PR #325(`3087c5207`, 제품 지문 `sha256:81ebf43d…2fe1`, 완료 항목 OV170-052·153·154·155·156·170·175·176·189·195 추가). 의도 병합 직전 develop 머리가 기록한 `a148bc1e4`인지 확인하고 병합, 게시까지 조정 세션이 제품 병합을 멈춤
- 후보 run 49924230057 성공. 실제 PC 영수증 PR #338(이 PC, Windows 11, 버려지는 사용자 루트): 새 설치·Claude·Codex·Antigravity·test.21에서 갱신·사용량 감시 통과, 미확인 호스트 없음. Claude 새 세션 확인은 미확인(이 작업 세션에서 새 세션 열기 불가). #338 CI의 macOS 작업 하나가 실행 서버를 받지 못해 1시간 40분 뒤 실패, 실패 작업만 다시 실행해 통과
- 다시 빌드 run 49965174175, 게시 run 49971155414 성공. 확인: npm `test` = `0.17.0-test.22`(꾸러미 6개), `latest` = `0.16.1` 그대로, GitHub 시험판 `v0.17.0-test.22`(`ee03a8b44`). 다시 빌드 중 develop에 문서만 바뀐 병합 2개(#345, #334)가 들어갔지만 제품 지문은 그대로
- 행렬 run 49972367435(요청 브랜치 `test/update-matrix-run/t22-public`, 직전 시험판 `0.17.0-test.21`): 판정 **실패**. 193실행 중 통과 163, 실패 4, 해당 없음 26(test.21: 154/13/26). 15작업 모두 실행(macOS 포함, 실행 서버 취소 없음)

| 운영체제 | 옛 버전 | 통과 | 실패 | 해당 없음 | test.21 실패 → test.22 실패 |
| --- | --- | --- | --- | --- | --- |
| linux | 0.10.1 | 10 | 1 | 3 | host-removed → host-removed |
| linux | 0.11.0 | 11 | 0 | 3 | host-removed·crash-leftovers → 없음 |
| linux | 0.13.1 | 11 | 0 | 3 | 없음 → 없음 |
| linux | 0.16.1 | 13 | 0 | 1 | 없음 → 없음 |
| linux | 직전 시험판 | 5 | 0 | 0 | 없음 → 없음 |
| macos | 0.10.1 | 10 | 1 | 3 | host-removed·crash-leftovers → host-removed |
| macos | 0.11.0 | 10 | 1 | 3 | host-removed·crash-leftovers → crash-leftovers(다른 문구) |
| macos | 0.13.1 | 11 | 0 | 3 | crash-leftovers → 없음 |
| macos | 0.16.1 | 13 | 0 | 1 | crash-leftovers → 없음 |
| macos | 직전 시험판 | 5 | 0 | 0 | 없음 → 없음 |
| windows | 0.10.1 | 12 | 0 | 2 | crash-leftovers → 없음 |
| windows | 0.11.0 | 12 | 0 | 2 | crash-leftovers → 없음 |
| windows | 0.13.1 | 11 | 1 | 2 | 없음 → crash-leftovers |
| windows | 0.16.1 | 14 | 0 | 0 | 없음 → 없음 |
| windows | 직전 시험판 | 5 | 0 | 0 | 직접 설치 갱신·`npx` 구조 → 없음 |

"직전 시험판"은 test.21 행렬에서 `0.17.0-test.20`, test.22 행렬에서 `0.17.0-test.21`.

- 수정 확인:
  - #314: Windows 직전 시험판 직접 설치 갱신과 `npx` 구조 경로 둘 다 통과
  - #317 `update` 경로: Linux·macOS 0.11.0 `host-removed` 통과(0.11.0 부모가 부르는 명령: 새 프로그램의 `update --scope user`)
  - #317 빈 claim 폴더·#316: test.21의 `crash-leftovers` 실패 7칸 중 6칸 통과(Linux 0.11.0, macOS 0.10.1·0.13.1·0.16.1, Windows 0.10.1·0.11.0). macOS 0.11.0은 다른 문구로 실패(아래)
- **macOS 0.16.1 "unresolved Forward host transition AntigravityPluginRefreshed"**: 이번 행렬에서는 **나타나지 않음**(모든 영수증에서 문구 0건). 이 칸은 통과했지만 옛 0.16.1 갱신기가 첫 시도에서 끊긴 설정을 스스로 마치고(프로그램 교체 안 함) 두 번째 시도에서 test.22로 갱신한 경로. 끊는 시점이 시간 기준(`stale_state.kill_delays`)이라 칸마다 남는 흔적의 모양에 차이 발생. 따라서 새 프로그램이 이 흔적을 푸는지는 **미증명**(해결 확인 아님)
- 남은 실패 4실행:
  - **`host-removed` Linux·macOS 0.10.1(2실행)**: 제품 결함, 원인 확인. 0.10.1 부모는 새 프로그램을 `install --scope user --hosts antigravity --apply`로 부름(0.11.0부터 `update`). #317은 `update` 경로만 고쳐서 `install` 경로는 호스트 프로그램(`agy`)이 없으면 여전히 종료 4("agy executable is unavailable; user installation was not changed"), 이어서 `--validate`도 종료 5(drift). WSL Ubuntu 24.04에서 npm 0.10.1 설정 → `agy` 제거 → npm test.22 실행 파일로 재현. 고칠 곳: 전에 설치한 적 있는 호스트가 사라졌을 때 `install --scope user`도 `update`와 같게 보류 기록 후 성공 보고
  - **`crash-leftovers` macOS 0.11.0(1실행)**: 제품 결함, 근본 원인 미진단. 옛 갱신기가 test.22를 설치한 뒤 자식 갱신이 실패하고, 두 번째 시도에서 새 프로그램이 종료 5: "antigravity host activation failed after user setup validation: user backup manifest is missing; antigravity recovery also failed: user backup manifest is missing"
  - **`crash-leftovers` Windows 0.13.1(1실행)**: 옛 0.13.1 갱신기는 설계상 막힘("installed Hive projection is missing: …/skills/knowledge-scan/agents/openai.yaml", #316 기준). 구조 명령 `npx -y aigent-hive@test update --confirm`이 test.22를 실행했지만 종료 5: "cannot verify retained replacement object for …/skills/knowledge-scan/agents/openai.yaml; exact prior object retained at …". 제품 결함, 근본 원인 미진단. test.21에서는 같은 칸이 통과했으니 끊긴 시점에 따라 나타나는 경로로 보임
  - 위 실패 칸의 "project answer not carried unchanged"·첫 실행 표시 없음·`remember without --scope` 지침 위반은 갱신 실패 뒤 옛 설치 사본이 남은 결과(종료 0 칸에는 없음)
- 증명 범위: 대표 칸 15작업 GitHub 호스트 실행기에서 실제 실행(Linux·macOS arm64·Windows), 수정 PR 셋의 대상 칸 확인. 미증명: 위 세 결함의 수정, 0.16.1 AntigravityPluginRefreshed 흔적 회복(이번 실행에서 나타나지 않음), `crash-leftovers` 칸의 재현성(끊는 시점이 시간 기준)

## 10. test.28 대표 칸 행렬(2026-12-24, OV170-089 닫기 점검)

- test.23 뒤 달라진 것: 밤 단계 수동 시작 run 50211982552(test.23, 칸당 14실행)는 12작업 모두 통과. 그 뒤 호스트 축과 직접 설치 낡은 상태 칸이 더해져 칸당 25실행(OV170-224), 플러그인 판이 패키지 판으로 변경(OV170-238). 둘 다 실제 실행기에서는 이번이 처음
- 클라우드 세션에서 시작(게시 없음, 저장소 비밀값 사용 없음). 영수증 묶음은 이 세션에서 내려받기 불가라 작업 기록의 실행별 줄과 판정 요약으로 진단

### 10.1 첫 실행: run 51515288829(`nightly`, develop `121a5c21`의 스크립트)

- 판정 **실패**: 300실행 중 통과 22, 실패 207, 해당 없음 46, 영수증 없음 25(macOS 0.13.1 작업 취소, 실행기 미배정). 실패 알림 문제 글 [#614](https://github.com/gvm1229/aigent-hive/issues/614) 자동 생성
- 원인 둘, 모두 행렬 스크립트 결함(제품 결함 아님)
  - 낡은 기대값(실패 대부분): "host plugin plugin.json is 0.17.0-test.28, expected 0.17.0". OV170-238 뒤 Antigravity·Claude 플러그인 `plugin.json`은 패키지 판(`0.17.0-test.N`)을 기록하고 Codex만 제품 판 유지. 스크립트는 세 호스트 모두 제품 판 기대
  - 직접 설치 `old-update.direct.crash-leftovers`(Linux 0.16.1, macOS 0.16.1, Windows 0.10.1·0.13.1·0.16.1): 옛 갱신기가 끊긴 설정만 마치고 종료 0, 프로그램은 옛 판 그대로. npm 설치 칸은 이 경우 한 번 재시도(기존 규칙)하는데, 직접 설치는 "후보 설치 완료"를 언제나 참으로 판단해 재시도 누락
- 수정(이 PR): 플러그인 판 기대값을 호스트별로 구분, 직접 설치의 후보 설치 여부를 실행 파일 지문으로 판단. 단위 시험 `HostAxisCell` 추가분

### 10.2 둘째 실행: run 51517901177(`test-release`, 고친 스크립트, 직전 시험판 `0.17.0-test.27`)

- 판정 **실패**: 315실행 중 통과 240, 실패 4, 해당 없음 46, 영수증 없음 25(macOS 0.10.1 작업 취소, 실행기 미배정)

| 운영체제 | 옛 버전 | 통과 | 실패 | 해당 없음 |
| --- | --- | --- | --- | --- |
| linux | 0.10.1 | 19 | 0 | 6 |
| linux | 0.11.0 | 19 | 0 | 6 |
| linux | 0.13.1 | 19 | 0 | 6 |
| linux | 0.16.1 | 23 | 0 | 2 |
| linux | 0.17.0-test.27 | 4 | 1 | 0 |
| macos | 0.10.1 | 영수증 없음 | - | - |
| macos | 0.11.0 | 19 | 0 | 6 |
| macos | 0.13.1 | 19 | 0 | 6 |
| macos | 0.16.1 | 23 | 0 | 2 |
| macos | 0.17.0-test.27 | 4 | 1 | 0 |
| windows | 0.10.1 | 21 | 0 | 4 |
| windows | 0.11.0 | 21 | 0 | 4 |
| windows | 0.13.1 | 20 | 1 | 4 |
| windows | 0.16.1 | 25 | 0 | 0 |
| windows | 0.17.0-test.27 | 4 | 1 | 0 |

- 대표 12작업 중 10작업 통과(Linux 4, macOS 3, Windows 3). 첫 실행의 직접 설치 `crash-leftovers` 실패 5칸 중 4칸은 재시도 판단 수정으로 통과
- 남은 실패 분류
  - **직전 시험판 `npm-first-run.npm.clean`(세 운영체제, 3실행)**: "host plugin plugin.json is 0.17.0-test.27, expected 0.17.0-test.28". test.27에서 `npm install -g aigent-hive@test` 뒤 첫 명령을 실행해도 호스트 플러그인 사본은 test.27 그대로. 첫 실행 변환은 제품 버전이 더 낮을 때만 시작하는데 두 시험판의 제품 버전이 같음(`upgrade/first_run.rs` `older_installation`). 기대값을 고치기 전에는 두 판 모두 `0.17.0`이라 보이지 않던 차이. 분류: 결정 필요([OV170-090](OV170-090.md) 5.4 질문 2). 칸 기준은 현행 유지
  - **Windows 0.13.1 `old-update.direct.crash-leftovers`(1실행)**: 갱신 경로 종료 0인데 설치된 프로그램은 0.13.1 그대로. 재시도 판단 수정 뒤에도 실패. 분류: 미진단, 진단 실행은 10.3
  - **macOS 0.10.1**: 실행기 미배정으로 취소. 실패 작업 다시 실행(시도 2) 요청, 결과는 10.3

### 10.3 진단 실행: run 51522050474(`test-release`, 옛 버전 `0.13.1`만, 실패한 실행의 명령 기록 출력 추가)

- 행렬 스크립트 추가(이 PR): 실패한 실행마다 명령, 종료 번호, 출력 끝 400자를 작업 기록에 출력(`run_cell.py` `failure_trace`). 영수증 묶음 없이 진단하기 위한 것
- **Windows 0.13.1 `old-update.direct.crash-leftovers`** 명령 기록
  - 옛 0.13.1 `hive.exe update --channel test --confirm` 두 번 모두 종료 0, 출력은 "Windows direct update handoff started; completion continues in the child process."와 "error: installed Hive projection is missing: .hive/marketplaces/antigravity/plugins/aigent-hive/skills/user-setup/references/recovery.md"
  - 뜻: 공개된 0.13.1의 Windows 직접 설치 갱신기는 자식 프로세스가 끊긴 설정 흔적을 보고 후보를 받기 전에 거절하는데, 부모는 종료 0. 후보(test.28) 실행 0회
  - 분류: 옛 프로그램의 동작(수정 불가), 제품 결함 아님. 다만 행렬 규칙은 "옛 갱신기의 자체 거절 → 구조 명령으로 판정"을 종료 번호가 0이 아닐 때만 적용(`matrix.old_updater_refused_own_leftovers`, 단위 시험이 종료 0은 제외로 명시)이라 이 칸은 실패 유지
  - 결정 필요: 규칙을 [갱신 행렬](../../architecture/update-matrix.md) 3장 문구("두 번 시도 뒤에도 옛 프로그램 그대로")대로 종료 번호와 무관하게 적용할지. 적용하면 이 칸은 구조 명령(`npx -y aigent-hive@test update --confirm`)이 합격 기준 전체를 통과해야 통과. 결정(2026-12-24): 적용. `matrix.py`와 단위 시험 변경, 실제 칸 확인은 다음 행렬
- **직전 시험판 `npm-first-run.npm.clean`** 명령 기록(Linux): `npm install -g aigent-hive@test` 뒤 `setup --scope user --show` 종료 0, `--version`은 test #28. 호스트 사본만 test.27. 10.2의 분석과 일치
- **macOS 0.10.1**: run 51517901177 시도 2에서 통과(25실행 중 통과 19, 해당 없음 6). 시도 2 판정: 315실행 중 통과 259, 실패 4, 해당 없음 52. 실패 4는 10.2의 네 칸과 동일
- 같은 진단 실행의 macOS 두 작업은 실행기 미배정으로 취소(판정과 무관, Linux 0.13.1 통과)

### 10.4 정리

- 대표 12작업(test.28, 고친 스크립트): 11작업 통과(Linux 4, macOS 4, Windows 3), Windows 0.13.1 한 칸은 위 결정 대기
- 직전 시험판 세 작업: `npm-first-run` 한 칸씩 결정 대기
- 제품 결함으로 분류한 칸: 없음
- 증명 범위: GitHub 호스트 실행기(Linux·macOS arm64·Windows)에서 공개 npm의 test.28로 실제 실행. 미증명: 이 PR의 제품 수정(다음 번호 시험판 필요), 실제 사용자 컴퓨터
- 요청 브랜치 셋(`test/update-matrix-run/` 아래 `nightly-0.17.0-test.28-20261224-051013`, `t28-closure`, `t28-closure-0131`)은 삭제 대기: 클라우드 세션에는 브랜치 삭제 권한 없음. 삭제 명령은 `git push origin --delete test/update-matrix-run/<이름>`
