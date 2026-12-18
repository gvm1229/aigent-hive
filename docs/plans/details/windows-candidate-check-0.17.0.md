# Windows 후보 확인을 GitHub Actions로 옮기기

> Plan version: 0.17.0
> Scope: source(출시 기반 설비, 제품 바이트 변경 없음)
> 기준일: 2026-12-18
> 체크리스트 ID 없음: 0.17.0 완료 기준 수(170)는 그대로

## 요청과 결정

- 2026-12-18 유지관리자: Claude cloud 세션이나 GitHub Actions에서 돌 수 있는 일은 거기서 돌림. 유지관리자 PC는 대부분 꺼져 있음. PC에서만 되는 일은 GitHub 이슈(`local-task` 꼬리표)로 추적(test.23의 PC 확인은 #370)
- 지금 번호 시험판 순서: 시험 의도 병합 → 후보 빌드 → 유지관리자 PC에서 Windows 후보를 격리 사용자 폴더에 설치해 `scripts/qualify-real-host-clients.py` 실행 → 영수증 `docs/releases/local-client/<버전>.json` PR·병합 → 후보 다시 빌드(영수증이 후보 커밋 안에 있어야 함) → 게시
- 바꾼 순서: 후보 빌드 안의 새 `windows-latest` 작업이 같은 확인을 돌리고 영수증을 산출물로 올림 → 게시가 그 산출물을 확인. PC 영수증 PR과 후보 재빌드가 빠짐
- 결정 이유: 같은 스크립트·같은 영수증 형식·같은 관문 검사를 쓰므로 확인 내용은 그대로, 장소만 바뀜. 영수증을 후보 run 번호·커밋·Windows 꾸러미 지문에 묶어 다른 후보의 영수증 재사용 차단
- 버린 대안: (1) 별도 워크플로를 후보 run 완료로 시작(`workflow_run`): 후보 run 성공 뒤에 따로 돌아 게시가 두 run을 묶어야 함. 후보 run 안의 작업이면 run 성공 조건에 포함. (2) CI가 영수증을 커밋: 쓰기 권한·후보 재빌드가 다시 필요

## test.22 PC 확인이 한 일(근거)

- 기록: `docs/releases/local-client/0.17.0-test.22.json`(커밋 `cdcac302`), 스크립트 `scripts/qualify-real-host-clients.py`
- 후보 Windows 꾸러미의 `hive.exe`를 npm 플랫폼 꾸러미 모양으로 놓고, 새 임시 폴더를 `USERPROFILE`·`CODEX_HOME`으로 지정
- 새 설치(`hive setup --scope user --quick-answers … --apply`), 호스트마다 `hive install --validate`와 읽기 전용 `<host> plugin list --json`
- 직전 공개 시험판(`--previous-package 0.17.0-test.21`)을 npm에서 받아 설치한 뒤 후보로 `hive update --non-interactive --confirm`
- 사용량 감시기 상태(임시 폴더에 없으면 실제 설치를 읽기만), Claude 새 세션 확인은 `unverified`(이유 기록)
- 관문 `scripts/check-test-release-gate.py --local-client-receipt-only`가 영수증의 판·제품 지문·단계 결과·경로 누출·미확인 이유를 검사

## 범위 밖

- `.github/workflows/ci.yml`·`update-matrix.yml`·`scripts/dev-check.py`(다른 세션 소유)
- 제품 바이트(`crates/`·`harness/`·꾸러미 스크립트): 제품 지문 불변
- 실제 게시·실제 후보 실행. test.23 진행 중 run 50198333573에는 손대지 않음
- 정식판 규칙(유지관리자 PC에 최신 시험판 설치·실제 세션 확인)은 그대로 local

## 단계

### W1. 확인 스크립트 확장 (`scripts/qualify-real-host-clients.py`)

- `--previous-from-npm`: `npm view aigent-hive versions --json`에서 `--package-version`보다 낮은 가장 새 판을 직전 판으로 고름. 순수 함수 `previous_published(package_version, versions)`(semver 순서: `0.16.1 < 0.17.0-test.21 < 0.17.0-test.22 < 0.17.0`)
- `stage_candidate`: 후보가 이미 설치된 npm 플랫폼 꾸러미(`node_modules/@aigent-hive/<플랫폼>/bin/`, `package.json` 판 일치) 안에 있으면 복사 없이 그 자리에서 사용. 아니면 지금처럼 복사
- `--candidate-run-id`·`--bind-artifact <파일>`(여러 번): 영수증에 `candidate = {run_id, source_commit, artifacts: {파일 이름: sha256:…}}` 추가
- 그 밖의 동작·영수증 키는 그대로

### W2. 관문 확장 (`scripts/check-test-release-gate.py`)

- 영수증 검사를 본문 검사(`check_receipt_text`)와 커밋된 영수증 읽기로 나눔. 기존 검사 하나도 안 뺌
- 새 `verify_candidate_receipt(path, head, …, run_id, dist)`: 본문 검사 + `candidate.run_id == run_id`, `candidate.source_commit == head`, 묶인 산출물에 Windows zip과 `aigent-hive-win32-x64-<판>.tgz`가 모두 있고 지문이 `dist/`의 파일과 같음
- CLI: `--local-client-receipt-only`에 `--receipt-file`·`--candidate-run-id`·`--candidate-dist`(셋 함께)

### W3. 후보 워크플로 (`.github/workflows/release.yml`)

- 새 작업 `windows-candidate-check`(시험 채널만, `needs: windows`, `windows-latest`, 비밀값·로그인 없음)
  1. 후보 커밋 확인, Python·Node 준비
  2. 이 run의 `release-x86_64-pc-windows-msvc` 받기 → zip SHA-256 확인, zip·npm 꾸러미 GitHub 증명 확인, zip `hive.exe`와 npm 꾸러미 `bin/hive.exe` 바이트 같음 확인
  3. npm 플랫폼 꾸러미를 임시 접두 폴더에 `npm install --ignore-scripts`
  4. Claude Code·Codex CLI를 npm으로 설치(로그인 없음). Antigravity는 공식 비대화형 설치 경로가 없어 winget 시도만(실패해도 계속). 없으면 `unverified`+이유
  5. 확인 스크립트(`--previous-from-npm`, Claude 세션 `unverified`+이유, 산출물 묶기) → 같은 작업에서 관문 파일 검사로 바로 판정(게시 전에 후보 run이 실패)
  6. 작업 요약, 산출물 `windows-candidate-check`(영수증) 업로드
- `release-*` 이름을 피해 umbrella·게시의 `release-*` 묶음에 섞이지 않게 함

### W4. 게시 워크플로 (`.github/workflows/release-publish.yml`)

- 기존 "local real-client receipt" 단계를 `release-*` 내려받기 뒤로 옮겨 바꿈
  - 후보 run에 `windows-candidate-check` 산출물이 있으면 받아서 파일 검사(run 번호·커밋·`dist/` 지문 묶음 포함)
  - 없으면(이 작업이 생기기 전에 만든 후보 run, 예: test.23) 지금처럼 커밋된 영수증 검사
- 다른 게시 검사(제품 판·출시 기록·증명·지문·바이트 동일성·`latest` 불변)는 그대로

### W5. 문서

- `.agents/directives/references/release-qualification.md`: 영수증 장소를 후보 run의 Windows 작업으로, PC 영수증은 예전 run의 대체 경로로
- `docs/plans/overhaul/venue.md`: 2026-12-18 결정과 `local-task` 이슈 규칙
- 실제 PC가 꼭 필요한 일(실제 PC 설치, 로그인된 실제 호스트 세션, Antigravity 앱)은 `local-task` 이슈로 남김

## 확인

- `python3 -m unittest tests.conformance.release.test_test_release_gate`(새 시험: 판 고르기, 제자리 사용, 파일 영수증 묶음 통과·다른 run·다른 커밋·지문 불일치·산출물 빠짐 거부)
- `python3 -m unittest discover -s tests/conformance/release`
- 워크플로 YAML 구문(`python3 -c "import yaml…"`), `python3 scripts/check-plan-state.py`(criteria 170 그대로)
- 이 컨테이너(Linux)에서 확인 스크립트를 로컬 빌드로 실제 Claude·Codex CLI와 돌려 영수증 모양 확인. Windows 작업 자체는 다음 시험판 후보 run에서 처음 실행됨(이 PR에서 실제 후보 실행 안 함)

## 증명하지 않는 것

- Windows 실행기에서 이 작업의 첫 통과: 다음 번호 시험판 후보 run이 첫 근거
- Antigravity 실제 호스트 확인: 실행기에서 설치되지 않으면 `unverified`로 남고 `local-task` 이슈로 확인
