# 갱신 행렬(OV170-089 출시 관문)

- 쉬운 요약: 0.17.0 미만 정식판 중 대표 4개(0.10.1·0.11.0·0.13.1·0.16.1, 2026-12-15 결정)를 세 운영체제에서 진짜로 설치하고, 그 버전으로 사용자 설정과 프로젝트 하나를 만든 뒤, 후보 버전으로 갱신해 보는 GitHub Actions 작업. 갱신 뒤에 "종료 0, 질문 0, 사용자 파일 그대로, 호스트 작동, 0.17.0 구조만 존재" 다섯 가지를 칸마다 확인
- 설계: [OV170-089](../research/overhaul/OV170-089.md) 5장, 계약: [업그레이드 계약](upgrade-contract.md) U2·U9
- 작업 파일: [`.github/workflows/update-matrix.yml`](../../.github/workflows/update-matrix.yml), 도구 [`scripts/update-matrix/`](../../scripts/update-matrix/)
- 메타데이터 관문: [`scripts/check-npm-metadata.py`](../../scripts/check-npm-metadata.py), 게시 작업(`release-publish.yml`)의 npm 게시 직전 단계. 1 MiB 클라이언트 한도(`update_discovery.rs` `MAX_METADATA_BYTES`)의 50%에서 경고, 90%에서 게시 금지(OV170-089 3.6), 버전마다 `aigentHive.productVersion` 없으면 실패

## 1. 칸 하나가 하는 일

| 순서 | 내용 |
| --- | --- |
| 준비 | 임시 사용자 루트(`HOME`)와 npm 접두 폴더 생성. 옛 버전을 공개 npm에서 설치(npm 전역 또는 그 버전 패키지의 직접 설치 스크립트) |
| 옛 상태 | 옛 버전으로 사용자 설정(`--quick-answers`)과 프로젝트 하나 설정, `~/.hive/config/projects.yml` 등록 확인 |
| 낡은 상태 | 아래 2장의 상태 하나 적용 |
| 갱신 | npm을 후보 저장소로 돌린 뒤 경로 하나 실행. 모든 명령은 터미널 없이, 입력을 닫은 채 실행 |
| 판정 | 아래 3장의 다섯 가지 확인, 결과를 JSON 영수증으로 저장 |

- 경로 네 가지
  - `old-update`: 옛 `hive update --confirm`(0.9.5부터 `--channel`·`--confirm` 있음)
  - `agent-replay`: 그 버전의 `product-update` Skill(0.8.0은 `hive-update`)이 시키는 `hive update`를 에이전트처럼 실행. 실패하면 Hive 출력의 `next_action`이나 구조 줄, 없으면 npm README의 구조 줄을 따라감. 같은 명령 반복은 실패(U8). 모델 호출 없음
  - `rescue-npx`: `npx -y aigent-hive@<태그> update`
  - `npm-first-run`: `npm install -g aigent-hive@<태그>` 뒤 아무 명령 하나(U2 첫 실행 이전)
- 설계상 막히는 옛 갱신: 묶음 A 전부, 묶음 D의 진행 기록 변조 상태. 옛 갱신이 실패하면 사용자 파일이 그대로인지 확인한 뒤 같은 칸에서 구조 경로를 실행하고, 그 결과로 판정
- 호스트: 모든 실행의 기본은 Antigravity 대역(`tests/fixtures/native-orchestration/agy-stub.py`). 실제 호스트 앱 없음
- 호스트 축(OV170-224): Codex·Claude 대역(`tests/fixtures/native-orchestration/plugin-host-stub.py`, 실행 파일 이름으로 호스트 구분)은 대표 칸만 실행
  - 대표 칸 규칙: 호스트마다 npm 설치·낡은 상태 경로(`public-test`는 `old-update`, `verdaccio`는 `rescue-npx`)로 깨끗한 상태와 `host-removed` 두 칸. 전체 작업 하나에 4칸 추가(세 호스트 × 전체 칸이면 실행 수가 세 배)
  - `host-lock`은 Antigravity만: Hive가 잠긴 플러그인 폴더를 알아보는 곳은 Windows의 Antigravity 단계 사본뿐(`pending_host.rs` `stage_locked`). Codex·Claude는 자기 사본을 따로 관리
  - 실행 이름: Antigravity는 `<경로>.<설치>.<상태>` 그대로, 다른 호스트는 끝에 `.<호스트>`(예: `old-update.npm.host-removed.codex`)
  - 대역 동작: 실제 Codex·Claude처럼 플러그인을 마지막으로 추가·설치·갱신할 때 읽은 판 번호를 계속 보고. 다시 추가하지 않은 갱신은 옛 판 번호 그대로라 실패
  - 직전 번호 시험판 작업(묶음 T)은 깨끗한 경로와 `host-lock`(npm·직접 설치)만 실행하므로 호스트 축 없음(OV170-340)

- 언어 축(OV170-362): 모든 실행의 기본은 영어. 직접 설치·깨끗한 상태만 한국어 설정으로 추가 실행
  - 0.16.1은 `old-update`·`rescue-npx` 두 칸, 직전 번호 시험판은 `old-update` 한 칸. 실행 이름 끝에 `.ko`
  - 0.16.1을 고른 이유: `hive --version`이 사용자 언어로 답하는 첫 대표 버전
  - `public-test` 방식만 실행. 직접 설치 스크립트의 내려받기 주소는 공개 npm 하나

## 2. 낡은 상태 묶음

| 상태 | 만드는 법 | 해당 없음이 되는 경우 |
| --- | --- | --- |
| `tampered-progress` | 설정 진행 기록의 `binding.target_id` 변경(장치 번호·inode가 바뀐 경우와 같은 모양) | 0.14.0 미만(지문 칸 없음) |
| `completed-progress` | 진행 기록을 `phase: complete`, 답 없음으로 둠(0.15.2 macOS 보고와 같은 모양) | `phase` 칸 없는 형식 |
| `crash-leftovers` | 옛 버전의 사용자 설정 쓰기를 실행 시간의 20·50·80% 지점에서 강제 종료 | 세 번 모두 강제 종료 전 완료 |
| `host-lock` | 호스트 플러그인 파일을 공유 없이 열어 둔 채 갱신 | Windows 밖(강제 잠금 없음), Antigravity가 아닌 호스트 |
| `crlf-checkout` | 프로젝트 글 파일 줄 끝을 CRLF로 | LF 글 파일 없음 |
| `host-removed` | 그 실행의 호스트 대역 실행 파일 삭제(`agy`·`codex`·`claude`) | 없음 |

- 낡은 상태 7종은 npm 설치와 직접 설치 양쪽에서 실행(OV170-224). Codex·Claude 칸은 위 1장 대표 칸 규칙

- 진행 기록이 없으면 옛 버전 자신의 `hive setup --progress save`(0.11.0부터)로 먼저 만듦
- 해당 없음: 정확한 이유와 함께 영수증에 기록, 판정에서 실패로 세지 않는 상태

## 3. 합격 기준(칸마다)

- 갱신 경로 종료 0. `host-lock`·`host-removed`에서도 종료 0이 기준이고, 옛 구조 검사(Hive 호스트 플러그인 사본 포함)는 그대로 적용
- `host-lock`·`host-removed`의 보류와 복구 재실행([업그레이드 계약](upgrade-contract.md) U6, OV170-224)
  - 갱신 직후, 다른 명령을 실행하기 전에 `~/.hive/install/pending-host-refresh.json`이 그 호스트를 적고 있어야 함
  - 잠김은 갱신이 끝나면 풀고, 삭제한 호스트 대역은 다시 설치한 뒤 보통 명령 하나(`hive knowledge subjects list`, `test_update_interaction.py`와 같은 명령) 실행
  - 그 뒤 보류 기록에서 그 호스트가 빠지고 아래 호스트 작동 확인을 통과해야 함. 실패 문구는 `after recovery:`로 시작
- `crash-leftovers`에서 옛 갱신기가 자기 설정 중단 흔적을 보고 후보를 설치하기 전에 멈추면(두 번 시도 뒤에도 옛 프로그램 그대로) 설계상 막힘과 같게 다룸: 공개된 옛 코드는 고칠 수 없으므로 사용자 바이트 보존을 확인하고 구조 명령(`rescue-npx`)이 이 합격 기준 전체를 통과해야 함. 후보가 설치된 뒤의 실패는 그대로 실패(OV170-089)
- 질문 0: 입력을 닫은 실행이라 질문은 곧 실패나 시간 초과. 미룬 질문 파일(`pending-questions.yml`) 존재는 기록만
- 사용자 파일 바이트 보존: 사용자 루트의 일반 파일·지식 파일, 프로젝트의 일반 파일·역할 메모, 프로젝트 답 파일(`role-seeds.yml`·`knowledge-scope.yml`)의 내용이 `project.toml`에 그대로
- 설치된 프로그램이 후보(`hive --version`에 `v<제품 버전>`, npm 설치는 전역 패키지 버전까지), 사용자 설정 표시 성공과 선택 값 유지
- 설치된 바이트가 후보: 작업 시작 때 저장소에서 받은 후보 묶음의 sha512(`dist.integrity`)를 직접 검증해 기록. 실행마다 npm 숨은 잠금 파일(`.package-lock.json`)의 버전·integrity와 설치된 실행 파일 SHA-256을 후보와 대조
- 호스트 작동: 대역에 Hive 플러그인과 `product-update` Skill, 플러그인 버전이 후보. Codex·Claude는 대역에 Hive 마켓플레이스와 플러그인이 있고, 대역이 보고하는 플러그인 판이 후보이며, Hive 마켓플레이스 사본(`~/.hive/marketplaces/<호스트>/plugins/aigent-hive`)에 `product-update` Skill
- 0.17.0 구조만: 사용자 루트에 `~/.hive/migrations/<제품 버전>.done`, 옛 진행 기록 위치 없음. 등록된 모든 프로젝트에 `.hive/project.toml`·`.hive/project.lock`이 있고 `project_store.rs` `STORED`의 옛 설정 파일 0

## 4. 저장소 방식 두 가지

| 방식 | 후보 위치 | 증명하는 경로 | 쓰는 때 |
| --- | --- | --- | --- |
| `public-test` | 공개 npm의 `test` 태그에 게시된 번호 시험판 | 네 경로 전부 | 정식판 관문과 밤·시험판 단계 |
| `verdaccio` | Release candidate 실행의 npm 묶음을 로컬 Verdaccio에 `latest`로 게시 | `rescue-npx`, `npm-first-run` | 게시 전 빠른 확인 |

- 이유: 옛 정식판 실행 파일은 `https://registry.npmjs.org/aigent-hive`를 코드에 박힌 주소로, 실행 파일에 내장된 인증서 목록(`ureq` + `webpki-roots`)으로 직접 조회. npm 설정이나 프록시로 로컬 저장소를 보게 할 방법 없음(v0.9.0–v0.16.1 태그와 develop에서 확인)
- 그래서 `verdaccio` 방식의 `old-update`·`agent-replay` 칸은 `unprovable`로 기록하고 판정에서 실패로 셈. 정식판 관문은 마지막 번호 시험판(정식판과 같은 제품 바이트)을 `public-test`로 돌림
- 로컬 저장소는 `aigent-hive`·`@aigent-hive/*`에 위쪽 저장소가 없어 후보만 보유. 옛 버전은 언제나 공개 npm에서 설치한 뒤 npm을 돌림

## 5. 단계별 범위와 예상 시간

| 단계 | 작업·실행 수 | 예상 벽시계(추정) |
| --- | --- | --- |
| `pr` | Linux 4작업 15실행: 대표 4개(0.10.1·0.11.0·0.13.1·0.16.1) 깨끗한 상태 1회씩, 0.16.1 낡은 상태 7종(npm)과 Codex·Claude 대표 4칸 | 약 20분 |
| `nightly` | 12작업 306실행: 대표 4개 × 세 운영체제 전체와 0.16.1 한국어 2칸씩 | 약 110분(Windows 0.16.1 작업 27실행 × 4분이 가장 김) |
| `test-release` | `nightly` + 직전 시험판 세 운영체제 8실행씩(깨끗한 상태 5 + `host-lock` 2 + 한국어 1), 15작업 330실행 | 약 110분 |
| `stable-full` | 12작업 306실행: `nightly`와 같은 칸(정식판 관문) | 약 110분 |

- 대표 칸(유지관리자 결정 2026-12-15): 25개 × 세 운영체제 전체 대신 B 0.10.1, C 0.11.0(Windows가 증명 못 하는 부모, 조용한 자체 마무리)·0.13.1(증명되는 부모), D 0.16.1. 묶음 A와 대표 칸 밖 버전은 [OV170-103](../research/overhaul/OV170-103.md) 안내로 처리
- `--versions` 목록을 주면 그 옛 정식판은 대표가 아니어도 어느 범위에서나 실행(문제 버전 재현용)

- 전체 작업 하나: 깨끗한 상태 7실행(세 경로 × 설치 2 + 첫 실행 1) + 낡은 상태 7종 × 설치 2 = 14실행 + Codex·Claude 대표 4실행 = 25실행. 0.16.1은 한국어 2실행을 더해 27실행
- 1실행 추정: Linux 2분, macOS 3분, Windows 4분(OV170-089 5.3, 캐시 따뜻할 때)
- 옛 버전 목록: 계획 작업이 `npm view aigent-hive versions --json`에서 0.17.0 미만 `X.Y.Z`만 선택. npm을 못 읽으면 [`stable-versions.json`](../../scripts/update-matrix/stable-versions.json). npm 목록에서 고정 목록의 버전이 빠지면 오류. 0.8.0은 Git 태그 없음(npm에만 있음)

## 6. 실행 방법

- 밤 실행(`schedule`, 매일 18:17 UTC = 한국 03:17, [계획](../archive/plans/ci-update-matrix-nightly.md))
  - 범위: `nightly` 단계, `public-test`. 후보는 계획 작업이 `npm view aigent-hive dist-tags.test`로 읽은 번호 시험판
  - 조용한 건너뜀(칸 0개, 성공 종료, 요약에 이유): `test` 태그가 번호 시험판(`X.Y.Z-test.N`)이 아님, 또는 그 버전에 `update-matrix-nightly-<버전>` 표시 묶음이 이미 있음
  - 표시 묶음: 판정을 낸 `nightly`·`public-test` 실행(밤 실행·수동 시작·push 요청, 통과·실패 모두)의 업로드, 90일 보관. 같은 시험판의 밤 재실행은 판정 한 번 뒤 중단. 표시 조회 실패 때는 건너뜀 없이 실행
  - 실패 알림: 밤 실행(그리고 아래 `--start-nightly` 실행)의 계획 실패, 판정 실패, 취소 때 `update-matrix` 표시 문제 글 하나를 열거나 갱신(열린 글이 있으면 본문 교체 + 실행 링크 댓글). 내용은 후보 버전, 실행 링크, 실행 수, 통과하지 못한 칸 최대 50줄. 절대 경로는 `<path>`, 토큰 모양 값은 `<redacted>`, 목록은 코드 블록 안([`nightly_issue.py`](../../scripts/update-matrix/nightly_issue.py))
  - 일시적 실패(실행기 부족·취소): `gh run rerun <실행 번호> --failed`. 판정 작업 재실행으로 표시 묶음과 판정 기록 교체. 다음 통과 확인 뒤 문제 글 닫기는 사람 몫
  - 제약: GitHub은 기본 브랜치(`main`)의 작업 파일로만 `schedule`을 실행. `main`은 정식판 출시 때만 바뀌므로 밤 실행은 다음 정식판(0.17.0) 뒤부터 작동
- 밤 단계 수동 시작(한 명령, `main` 반영 전 대체 수단)

  ```bash
  python scripts/update-matrix/request.py --start-nightly
  ```

  - 동작: npm `test` 태그 조회와 같은 요청 검사 → `origin/develop` 위에 요청 파일 하나만 더한 커밋 생성(작업 트리·현재 브랜치 변경 없음) → 브랜치 정책·커밋 작성자 검사 → `test/update-matrix-run/nightly-<버전>-<UTC 시각>`로 푸시
  - `--dry-run`: 커밋만 만들고 푸시 안 함. `--remote`·`--base`로 원격·기준 브랜치 변경
  - 필요: [커밋 규칙](../guides/commit-rules.md)의 git 작성자 설정, npm, 푸시 권한. 판정 기록 뒤 출력된 삭제 명령으로 브랜치 삭제
- GitHub Actions의 `Update matrix` 수동 실행(`workflow_dispatch`)
  - `scope`: `pr`·`nightly`·`test-release`·`stable-full`
  - `registry`: `public-test`(기본) 또는 `verdaccio`
  - `package_version`: 후보 npm 버전. `public-test`는 지금 `test` 태그와 같아야 함
  - `candidate_run_id`: `verdaccio`일 때 성공한 Release candidate 실행 번호
  - `previous_test_version`: `test-release`일 때 직전 번호 시험판
  - `versions`: 일부 옛 버전만 돌릴 때 쉼표 목록
  - `expected_integrity`: 출시 영수증의 umbrella 묶음 sha512 값
  - `release_run_id`: 이 Release candidate 실행의 `release-npm-umbrella` 묶음에서 기대 integrity 계산(`verdaccio`는 `candidate_run_id`가 기본)
  - `stable-full`은 둘 중 하나가 없으면 계획 단계에서 실패
- push 요청 실행: GitHub은 기본 브랜치(`main`)에 있는 작업 파일만 수동 실행. 이 작업 파일이 `main`에 들어가기 전에는 이 방법 사용
  - develop에서 `test/update-matrix-run/<이름>` 브랜치를 만들고 `.github/update-matrix-request.json`을 커밋해 푸시
  - 요청 파일: 수동 입력과 같은 키만 허용하는 JSON 객체, 값은 모두 문자열. 예: `{"scope": "pr", "package_version": "0.17.0-test.14", "versions": "0.15.2,0.16.1"}`. `registry`를 빼면 `public-test`
  - [`request.py`](../../scripts/update-matrix/request.py)가 수동 입력과 같은 규칙으로 검사. 모르는 키, 문자열이 아닌 값, 허용 밖 값, 다른 브랜치의 push는 칸 시작 전에 실패
  - 판정 요약에 시작 방식(`push`·`workflow_dispatch`), 요청 커밋, 요청 파일 sha256, 실행 시도 번호 기록. 정식판 관문의 기대 integrity 검사는 시작 방식과 무관하게 동일
  - push 실행의 저장소 비밀값 사용: 없음
  - 판정을 기록한 뒤 그 브랜치 삭제(`git push origin --delete test/update-matrix-run/<이름>`)
- 로컬 확인: `python scripts/update-matrix/matrix.py plan --scope nightly --registry public-test`로 계획만 출력. `run_cell.py --plan-only`로 작업 하나의 실행 목록 출력. 실제 실행은 GitHub 호스트 실행기와 일회용 macOS 가상 머신(11장) 밖에서 거부(실제 공개 실행 파일이 사용자 루트·예약 작업을 건드릴 수 있어서). GitHub의 환경 변수를 복사한 컴퓨터도 계정 기록 확인에서 거부

## 7. 결과 읽기

- `Update matrix verdict` 작업의 요약 표: 운영체제·옛 버전별 실행 결과 수와 통과하지 못한 실행 목록
- 실행 상태
  - `pass`: 다섯 가지 모두 통과
  - `fail`: 판정 실패. 영수증 `violations`에 이유. 작업 기록과 판정 요약에 이유 전부를 표시(OV170-340)
  - `arrange-failed`: 옛 버전 설치나 옛 상태 만들기 실패. 그 버전을 지원한다고 말할 수 없으므로 실패로 셈
  - `not-applicable`: 그 버전에 없는 상태(2장 표의 이유)
  - `unprovable`: 그 저장소 방식으로 증명할 수 없는 경로(4장)
- 칸별 영수증: `update-matrix-receipt-<운영체제>-<버전>` 묶음의 JSON. 후보 칸(`candidate`: 정확한 패키지 버전, umbrella·플랫폼 묶음 integrity, 실행 파일 SHA-256, 작업 시작·끝의 `test` 태그), 명령마다 종료 번호, 걸린 시간, 출력 끝 2,000자, 에이전트 흉내 단계 기록
- 판정 통과 조건
  - 계획한 모든 작업의 영수증이 있고 모든 실행이 `pass` 또는 `not-applicable`
  - 모든 영수증의 후보 버전·integrity가 하나, 모든 실행의 설치 바이트가 그 값과 일치
  - 기대 integrity가 있으면 그 값과 일치. `stable-full`은 기대 integrity 필수
  - 작업 중 `test` 태그가 옮겨지면 그 작업은 실패. 다른 바이트를 시험한 행렬은 통과 불가
- 취소된 작업(2026-12-08 조사, PR CI 실행 40여 개)
  - macOS 작업만 따로 취소: GitHub 호스트 macOS arm64 실행기 부족. 주석 `The job was not acquired by Runner of type hosted even after multiple attempts`, 실행기 이름 비어 있음. 시간 제한 초과 아님(이 행렬 `timeout-minutes` 240)
  - 세 운영체제 작업이 같은 시각에 함께 취소: 같은 PR의 새 푸시가 `ci.yml` 동시성 그룹으로 옛 실행을 끊은 것. 의도된 동작. 이 행렬 작업 파일은 `cancel-in-progress: false`
  - 대처: 작업 파일·기준 변경 없이 `gh run rerun <실행 번호> --failed`로 영수증 없는 작업과 판정 작업만 다시 실행. PR CI의 `Protected merge gate`도 같은 방법
  - 영수증 없는 작업은 계속 실패로 셈(완화 금지). `stable-full`은 macOS 다시 실행 시간 여유 필요
  - 실행기를 한 번도 받지 못한 macOS 칸은 로컬 가상 머신의 영수증으로 채우기 가능(11장)
- 다시 실행 확인(2026-12-08, push 실행 47932570980·47934420966, Linux, 후보 0.17.0-test.14)
  - 작업 하나만 다시 실행한 경우: 판정 작업이 1차 시도에서 남은 다른 작업의 영수증도 함께 내려받기
  - 첫 문제: 다시 실행한 작업이 같은 이름 묶음을 하나 더 올려, 어느 영수증이 쓰일지 불확정
  - 수정: 묶음 이름에 `-attempt-<번호>` 추가, 작업마다 가장 큰 시도 번호의 영수증만 판정. 요약 표의 `시도` 칸에 사용한 시도 표시
  - 고친 뒤 결과: 0.9.4 작업만 다시 실행 → 표에 0.9.4는 시도 2, 0.15.2는 시도 1
- 설치 바이트 확인
  - 배경: `npm install -g`는 숨은 잠금 파일을 만들지 않는 구조
  - 방법: 설치된 패키지 파일(그 안의 `node_modules` 제외) 전체의 경로·내용 해시를 검증한 후보 묶음의 파일 목록과 대조. 잠금 파일이 있으면 그 integrity도 대조

## 8. 지금 실패가 정상인 칸

- 첫 실행 이전 표시(`~/.hive/migrations/0.17.0.done`), 등록 프로젝트 같은 실행 안 변환, Windows 옛 부모 조용한 자체 마무리, `npx` 구조 경로의 전역 설치 교체, npm README 맨 위 구조 줄은 OV170-089 구현 전이라 해당 칸 실패가 정상
- 기준 완화 금지. 구현이 들어오면 같은 기준으로 통과가 목표

## 9. 증명 범위

- 로컬 확인(Windows 11): Python 단위·계약 시험, 작업 파일 YAML 읽기, 계획 출력, 가짜 후보 묶음을 로컬 Verdaccio 6.11.4에 게시해 `latest`가 후보만 가리키는지 확인
- 증명(GitHub Linux 실행기, push 실행): 다시 실행 영수증 수집, 묶음 대표 네 버전의 옛 갱신이 후보 바이트를 정확히 설치(B·C·D), 묶음 A 옛 갱신의 설계상 거부와 구조 경로 종료 0
- 증명(세 운영체제, 밤 단계 수동 시작 실행 [50211982552](https://github.com/gvm1229/aigent-hive/actions/runs/50211982552), 후보 test.23): 대표 12작업 판정 통과, 밤 실행 표시 묶음 생성과 조회
- 미증명: Codex·Claude 칸, 직접 설치의 낡은 상태 칸, `host-lock`·`host-removed`의 보류·복구 확인(OV170-224, 계획 생성과 단위 시험까지만 확인), macOS·Windows 칸, 묶음 A 옛 갱신이 터미널에서 `latest`를 따라 내려받는 단계(10장), 0.17.0 변환 기능이 들어간 후보(test.15)의 칸 통과(GitHub 호스트 실행기 필요), macOS·Windows 실행기 동작, 각 옛 버전의 `--quick-answers` 형식 수용(0.13.1·0.16.1만 기존 공개 갱신 시험에서 확인), 1실행 시간

## 10. 정식판 게시 뒤 확인(묶음 A)

- 이유: 묶음 A(0.9.0–0.9.4) 옛 갱신에는 `--channel`·`--confirm`이 없고, 터미널 없는 실행은 거부. 그래서 그 옛 갱신이 `latest`를 따라 직접 내려받는 단계는 정식판 게시 전 행렬로 증명 불가
- 시점: 0.17.0 정식판 게시 직후 한 번. Linux·macOS
- 방법: 버려도 되는 사용자 루트에 실제 0.9.0과 0.9.4를 설치하고, 가짜 터미널로 `hive update`를 실행해 확인 질문에 답함. Linux `script -qec "hive update" /dev/null`, macOS `script -q /dev/null hive update`
- 결과 기록
  - 0.17.0에 도달하면 묶음 A 증명 완료
  - 실패: 그 오류가 README 구조 줄(`npx` 갱신 명령)로 사용자를 이끄는지 확인, 출시 기록에 알려진 한계로 기록(0.9.x 코드는 수정 불가)
- 게시 차단 여부: 차단 없음, 증거 기록만

## 11. 로컬 macOS 가상 머신(OV170-442)

- 쉬운 요약: GitHub의 Apple silicon 실행기가 부족해 macOS 칸이 시작도 못 하고 취소되는 때를 위한 두 번째 실행 장소. 유지관리자의 Mac에서 Tart로 만든 macOS 15 가상 머신을 칸마다 새로 복제해 쓰고 바로 삭제
- 결정(유지관리자, 2026-12-28): Intel 실행기는 Apple silicon을 증명하지 못해 제외. 가상 머신은 Mac 세션이 준비
- 지금 상태: 측정과 비교 완료(2026-12-28, macOS 15.7.7). 0.17.0-test.37 칸과 0.13.1 칸의 결과가 GitHub 실행 52126482772와 실행마다 일치. 0.17.0-test.39 후보의 0.17.0-test.38 칸과 0.11.0 칸도 GitHub 실행 52209580095와 일치(저장된 비교). [`local-vm.json`](../../scripts/update-matrix/local-vm.json)에 비교 결과가 저장되기 전에는 합친 판정 불가. `state`가 `not-measured`이면 모든 컴퓨터에서 거부

### 실행 조건

`run_cell.py --place local-vm`은 아래 조건을 모두 확인하고, 하나라도 어긋나거나 읽지 못하면 그 이름을 적고 거부([`place.py`](../../scripts/update-matrix/place.py)).

| 조건 | 내용 |
| --- | --- |
| `measured` | 가상 머신과 실제 Mac의 측정값이 모두 있고, 모델 이름을 포함해 서로 다른 값 |
| `platform` | Apple silicon의 macOS |
| `virtual-machine` | `kern.hv_vmm_present`가 1. GitHub 실행기도 가상 머신일 수 있어 이 값만으로는 증명 불가 |
| `hardware` | 모델, CPU 이름, 제조사, 가상 장치 이름이 측정값과 일치 |
| `os-version` | 측정한 macOS 버전과 일치 |
| `tools` | Node v24.24.0, npm 11.21.3, Python 3.13.17(GitHub 실행 52126482772의 버전) |
| `dedicated-user` | 계정 기록과 `HOME`이 모두 전용 사용자 `hivematrix`, `/Users/hivematrix` |
| `accounts` | 사람용 계정 수가 측정값과 일치 |
| `no-github-variables` | GitHub Actions의 환경 변수 없음 |
| `no-credential-variables` | 토큰·비밀번호 이름의 환경 변수 없음 |
| `no-shared-folders` | 공유 폴더와 외부 볼륨 없음 |
| `clean-home` | 사용자 폴더에 Hive·Claude·Codex·Gemini 데이터, 로그인 정보, 낯선 항목 없음 |
| `no-host-apps` | Claude·Codex·ChatGPT·Antigravity·Gemini 앱 없음 |
| `free-disk` | 여유 20 GiB 이상 |
| `clone-marker` | 이 실행을 위해 복제본이 켜진 뒤 만든 일회용 표시. 칸·패키지·일회용 값의 일치 필요, 한 번 쓰면 재사용 불가 |

### 가상 머신 준비와 측정

1. 여유 20 GiB 확보: 기본 50 GB 이미지는 여유 18 GiB라 가상 디스크를 60 GB로 확대. 전용 사용자를 만들기 전에 이미지의 원래 관리자 계정으로 `diskutil repairDisk`, `diskutil apfs resizeContainer` 실행. 기준값 하향 금지
2. macOS 15 Tart 이미지에 전용 사용자 `hivematrix` 추가, 자동 로그인 설정, 그 사용자로 Tart guest agent 실행
3. `/opt/hive-matrix/bin`에 위 버전의 `node`, `npm`, `python3` 연결. python.org 설치본은 `Install Certificates.command`까지 실행. 빠뜨리면 모든 칸이 `CERTIFICATE_VERIFY_FAILED`로 시작 전에 실패(2026-12-28 실측)
4. 측정(읽기 전용, 계정 이름과 일련번호 출력 없음)

   ```bash
   tart exec -i <가상 머신> /usr/bin/env -i HOME=/Users/hivematrix PATH=/opt/hive-matrix/bin:/usr/bin:/bin:/usr/sbin:/sbin /opt/hive-matrix/bin/python3 - probe < scripts/update-matrix/place.py > vm.json
   python3 scripts/update-matrix/place.py probe > real-mac.json
   ```

5. 두 결과 저장: `python scripts/update-matrix/place.py record --vm vm.json --real-mac real-mac.json`. 바뀐 `local-vm.json`은 PR로 병합
6. 이미지를 바꾸면 측정과 비교를 처음부터 다시 실행

### 실행

```bash
python3 scripts/update-matrix/local_vm.py --commit <GitHub 실행의 커밋> --package-version 0.17.0-test.N \
  --cells 0.11.0 --base-image <이미지> --output <새 폴더>
```

- `--commit`은 GitHub 실행의 head 커밋 40자리. 이 컴퓨터에 없으면 `git fetch origin <커밋>`
- 칸마다 새 복제본 하나. 커밋의 파일을 넣고 영수증과 기록만 꺼낸 뒤, 실패나 Ctrl-C 뒤에도 복제본 삭제. 삭제 실패는 이름과 함께 보고
- 커밋의 파일은 16 MiB씩 나눠 전달. Tart 2.43.0은 `tart exec` 한 번의 입력이 64 MiB이면 `Transport became inactive`로 끊고 32 MiB는 통과(2026-12-28 측정). 합친 묶음의 sha256이 Mac의 원본과 같을 때만 풀고, 다르면 그 칸은 실패
- 강제 종료(`kill -9`)나 정전 뒤에는 `hive-matrix-` 복제본이 남을 가능성. 다음 실행이 그 이름을 적고 거부하므로 `tart delete <이름>`으로 삭제
- 동시에 최대 둘(Apple 사용권), 기본 하나(메모리 16 GB). 이미 켜진 다른 가상 머신도 수에 포함
- GitHub 실행기 등록, 토큰 전달, 폴더 공유 없음
- 알고 받아들인 위험: Tart 기본 네트워크를 쓰므로 가상 머신 안의 프로그램이 Mac과 같은 네트워크의 다른 장치에 접속 가능.
- 알려진 차이: 가상 머신 이미지는 SIP이 꺼진 상태. 실제 Mac의 기본값과 다르므로 비교 결과가 다르면 먼저 확인

### 쓰기 전 비교

GitHub에서 통과한 두 칸(직전 시험판 칸과 0.13.1)을 가상 머신에서도 실행해 실행마다 결과가 같은지 확인. 기준은 GitHub 실행 52126482772, 후보 0.17.0-test.38. npm `test` 태그가 이미 다음 시험판이면 그 시험판의 GitHub 실행 사용.

```bash
python3 scripts/update-matrix/local_vm.py --commit <측정값이 들어간 커밋> --package-version 0.17.0-test.38 \
  --cells 0.17.0-test.37,0.13.1 --base-image <이미지> --output <비교 폴더>
python scripts/update-matrix/joined.py compare --run-id 52126482772 --local <비교 폴더> --out <새 폴더> --record
```

- 같으면 `--record`가 결과를 `local-vm.json`에 저장. 이 기록 없이는 합친 판정 불가

### 합친 판정과 정식판 규칙

```bash
python scripts/update-matrix/joined.py verdict --run-id <GitHub 실행> --local <출력 폴더> --out <새 폴더> \
  --expected-integrity <출시 영수증의 sha512>
```

- 규칙: 로컬 영수증은 GitHub이 실행기 부족으로 한 번도 시작하지 못한 macOS 칸에만 사용. 정식판 관문(`stable-full`)도 같은 규칙이며 예외 없음
- 사람의 확인 방법: 판정 글의 작업 링크를 모두 열어, 모든 시도가 `cancelled`이고 단계가 0개이며 `The job was not acquired by Runner of type hosted even after multiple attempts`가 적혀 있는지 확인
- GitHub에서 한 번이라도 시작한 칸은 통과·실패와 관계없이 교체 불가. 로컬에서 실패한 칸을 다시 실행했으면 앞의 실패 영수증도 보관하고 기록에 명시
- 두 쪽의 커밋, 행렬 도구, 범위, 패키지 바이트의 완전한 일치 필요. 실행 수와 합격 기준은 7장 그대로
- 중복, 누락, 실패, 다른 패키지의 영수증은 실패
- GitHub의 `Update matrix verdict` 작업은 빠진 칸을 계속 실패로 판정. 로컬 영수증만 넣은 일반 판정(`aggregate.py`)도 실패
- 로컬 영수증이 증명하지 않는 것: GitHub이 보증하는 실행 출처. 유지관리자의 Mac에서 만든 파일이라 GitHub의 기록으로 되짚을 수 없고, 그 Mac을 쓰는 사람을 믿는 만큼만 유효
