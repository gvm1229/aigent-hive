# CI 구성과 속도

`.github/workflows/ci.yml`의 작업 구성, 변경 분류, 시간 측정 근거. 결정 기록: [CI 속도 계획](../plans/active/0.17.0-ci-speed.md), [PR 빠른 검사 기록](../research/overhaul/OV170-301.md), [관련 시험 선택 기록](../research/overhaul/OV170-287.md), [이전 단축 계획](../archive/plans/ci-speed-up.md).

## 실행 시점

| 시점 | 실행하는 시험 |
| --- | --- |
| `develop`으로 가는 PR | 빠른 검사와 관련 문서 시험. 사용량 모니터를 바꾼 PR은 Linux 모니터 확인 추가. 나머지 관련 시험은 [작업자가 직접 실행](#작업자의-관련-시험) |
| `full-ci` 표시를 붙인 PR | 전체 |
| `main`으로 가는 PR | 전체 |
| `develop` push | 전체. 최신 커밋만. 새 push가 이전 커밋의 실행을 취소 |
| `main` push | 전체. 커밋마다 따로 실행 |
| 번호 시험판 제작(`release.yml`) | 사실 문서 지문의 일치 확인 뒤 시작. 같은 커밋의 `develop` 전체 실행과 동시 진행 가능 |
| 번호 시험판 게시(`release-publish.yml`) | 같은 커밋의 `develop` 전체 실행과 제작 실행이 모두 통과한 뒤에만 진행 |

## PR의 빠른 검사

`Fast checks` 작업 하나. Linux 실행기 1대.

- `python scripts/dev-check.py quick`: Rust 서식, 계획·지침·링크·공개 문서·출시 노트·사실 문서·문체 검사
- `cargo check --workspace --all-targets --all-features --locked`: Rust 빌드가 읽는 파일을 바꾼 PR에서만 실행
- 문서 시험: `documentation` 묶음에서 바뀐 파일을 읽는 모듈만 실행. `hive` 빌드 불필요. 어떤 파일을 바꿔도 삭제한 기능의 이름 검사(`test_removed_features`) 포함
- 별도 작업 파일의 기존 검사 유지: 브랜치 이름과 커밋 작성자(`Branch policy`), 모델 표
- 정적 분석(`cargo clippy`)과 나머지 시험: `develop` 전체 실행에서만 실행. Windows 전용 코드의 컴파일도 동일

### 사용량 모니터 확인

`Usage monitor (Linux)` 작업. `crates/hive-cli/src/usage_monitor*`나 `unix-monitor-ci.py`를 바꾼 PR에서만 실행. `hive`를 빌드하고 실제 systemd 사용자 세션으로 켜기·끄기·삭제 확인. 약 6분이라 빠른 검사와 나란히 실행. 전체 실행에서는 Linux 통합 작업이 같은 확인 담당.

### PR에서 전체 실행 요청

PR에 `full-ci` 표시 추가. 표시가 있는 동안 새 커밋마다 전체 실행, 표시를 지운 뒤의 커밋부터 빠른 검사.

```text
gh pr edit <번호> --add-label full-ci
```

- 요청 대상: 작업 파일(`.github/`), 실행기(`scripts/ci/`, `scripts/test-lanes.py` 등), 시험 도우미(`tests/conformance/support/`), Cargo 설정, 도구 버전을 바꾼 PR. 자동 전체 실행 없음
- 표시를 붙이면 전체 실행이 빠른 검사와 나란히 시작. 먼저 시작한 빠른 검사는 취소 없이 완료(OV170-347)
- 다른 표시를 추가해도 CI 한 번 더 실행. 같은 종류의 실행이 끝난 뒤 시작하므로 전체 실행 중에는 표시 변경 자제
- 실행 취소는 새 커밋이 올라올 때만 발생. 취소된 실행의 실패 표시는 이전 커밋에만 남고 PR 화면에는 미표시. 근거: [기록](../research/overhaul/OV170-347.md)

## 작업자의 관련 시험

작업을 맡은 작업자가 PR 보고 전에 자기 컴퓨터나 클라우드 환경에서 실행.

```text
python scripts/test-lanes.py --related --base origin/develop </dev/null
```

- 선택: 기준 커밋 이후 바뀐 파일(커밋 전 변경과 새 파일 포함)을 연결 표와 비교
- 실행: 관련 Python 모듈, 바뀐 crate의 Rust 시험. 필요한 경우 `hive` 빌드 포함
- 출력 마지막의 `related:` 부분: 통과 여부, 운영체제, 실행하지 않은 항목. 보고에 그대로 사용
- 실행하지 않은 시험: `develop` 전체 실행 전까지 미검증

## 변경 분류

`Classify tracked change risk` 작업이 `scripts/ci/classify-changes.py`로 실행할 작업을 결정. `ci.yml`은 그 출력만 사용.

| 출력 | 의미 |
| --- | --- |
| `scope` | `documentation`(빌드가 읽지 않는 사람용 문서만 변경) 또는 `product` |
| `platform` | `full`이면 Windows에서 결과가 달라질 수 있는 변경. `skip`은 모든 제품 경로가 Linux 전용 목록에 속할 때만 |
| `selection` | `all`(전체) 또는 `quick`(빠른 검사만) |
| `quick`·`compile` | 빠른 검사 작업의 실행 여부, 그 안의 Rust 컴파일 확인 여부 |
| `documentation` | 빠른 검사가 실행할 문서 시험 모듈의 이름 |
| `monitor` | 사용량 모니터 확인의 실행 여부 |
| `macos` | macOS 작업의 목록. 작업마다 `scripts/mac-local-checks.py`의 단계 이름과 조각 번호 |
| `conformance`·`windows` | Python 시험 작업의 목록. 작업마다 모듈 이름과 조각 번호 |
| `rust`·`rust_packages`, `unit`·`unit_packages` | Linux·Windows Rust 시험의 조각과 패키지 |
| `copier`·`smoke`·`transfer` | Copier, Windows 화면·삭제 확인, 운영체제 간 이전의 실행 여부 |

판정 중 오류가 나면 전체 실행.

### 연결 표

`tests/conformance/test-links.json`. 시험 모듈·Rust 패키지·특별 작업마다 읽는 경로를 기록하며 `--related`가 사용.

- `cli_modules`: `hive` 빌드가 필요한 모듈. 나머지만 선택되면 빌드 생략
- `no_linked_module`: 연결된 Python 모듈이 없음을 확인한 경로
- 연결 표를 바꾸는 작업: 이전 표와 새 표를 함께 적용. 연결 삭제와 그 시험의 생략이 한 번에 일어나는 일 방지
- 표에 없는 경로와 위의 `full-ci` 요청 대상: 관련 시험만으로 증명 불가. 명령이 해당 경로와 함께 `full-ci` 표시를 안내

### 시험이나 파일을 추가할 때

- 새 시험 모듈: `lanes.toml`에 배정하고 `test-links.json`의 `modules`에 읽는 경로 추가. `hive`를 실행하면 `cli_modules`에도 추가. 빠지면 `test_ci_pipeline.py` 실패
- 새 폴더나 파일: 관련 모듈의 경로에 추가. 추가 전에는 `--related`가 전체 실행 요청을 안내
- Windows CI에서 실행하지 않는 새 스크립트·시험: 분류기의 Linux 전용 목록에 추가
- `develop` 전체 실행에서만 실패한 시험: 원인 파일과 시험의 연결을 표에 추가

## 병합 관문

필수 검사 `Protected merge gate`(main 규칙) 하나. 분류기가 고른 작업은 성공, 고르지 않은 작업은 `skipped`여야 통과. 고른 작업의 실패·취소·생략, 고르지 않은 작업의 실행, 분류 작업의 실패는 모두 관문 실패. 취소된 실행의 관문도 실패. GitHub는 건너뛴 필수 검사를 통과로 취급하므로 관문의 `always()` 조건 변경 금지.

## `develop` 전체 실행의 실패 알림

- `Report the develop full run` 작업이 `develop-full-run` 표시가 붙은 이슈 하나를 생성하거나 갱신. 내용은 커밋, 실행 주소, 실패한 작업
- 최신 `develop` 커밋의 결과만 반영. 실패하면 생성·갱신, 통과하면 자동 종료
- 새 push로 취소된 실행: 실패도 통과도 아님. 이슈 변경 없음
- 이슈가 열린 동안 시험판 게시 금지. `release-publish.yml`은 해당 커밋의 전체 통과가 없거나 실행 중이면 중단(`scripts/ci/develop-full-run.py require`). 취소된 실행도 통과가 아니므로 중단
- 시험판 제작의 판 번호 확인: `check-release-version.sh --source-only`는 글자 비교, `--binary`는 만든 프로그램에 질문. 제작·게시 작업에서 옵션 없는 호출(개발 빌드) 금지. 근거: [기록](../research/overhaul/OV170-443.md)
- 시험판 제작: 전체 실행의 완료를 기다리지 않고 시작 가능. 게시가 끝날 때까지 병합 금지. 새 병합은 전체 실행을 취소해 게시 불가. 이전 커밋의 실행을 다시 시작하면 최신 커밋의 실행이 취소되므로 금지

## macOS 검사

GitHub의 애플 실리콘 실행기는 부족해 몇 시간씩 대기(2026-12-23 일상 CI에서 제외). 전체 실행은 인텔 맥 실행기만 사용(OV170-342). `full-ci` 표시가 없는 `develop` PR의 병합에는 맥 결과 불필요.

| 검사 | 실행 장소 | 시점 |
| --- | --- | --- |
| 정적 분석, 갱신 계약, Skill 전달 확인, 단위 시험 | GitHub의 인텔 맥, `ci.yml`의 `macOS checks` | 전체 실행마다 |
| 위 검사의 애플 실리콘 실행, 운영체제 간 이전 | 유지관리자의 맥, `python3 scripts/mac-local-checks.py` | 유지관리자가 맥 세션을 연 때 |
| 출시용 애플 실리콘 파일의 실행 | 유지관리자의 맥, `python3 scripts/mac-local-checks.py --candidate-run <실행 번호>` | 정식판 전, 후보마다 |
| 설정 화면, 옛 판 갱신, 삭제 | GitHub, `macos-hosted-checks.yml` | 정식판 전 |

- `macOS checks`는 `scripts/mac-local-checks.py`의 단계를 그대로 실행. 목록은 `scripts/ci/classify-changes.py`의 `MACOS_CHECKS`
- 애플 실리콘에서만 나는 문제는 `macOS checks`로 확인 불가
- 출시용 애플 실리콘 파일은 GitHub의 인텔 맥에서 제작(2026-12-23 유지관리자 결정, 시험 빌드 통과). GitHub 출처 증명 유지, 실행 확인만 맥 로컬
- 설정 화면·옛 판 갱신·삭제 시험은 사용자 설치를 바꾸므로 일회용 GitHub 컴퓨터에서만 실행
- 규칙과 정식판 조건: [로컬 검사 지침](../../.agents/directives/references/local-ci.md)

## 속도 요인

- 시험 빌드의 의존 crate 최적화: `Cargo.toml`의 `[profile.dev.package."*"] opt-level = 3`. 시험이 최적화 없는 `hive`를 수천 번 실행하고 시험 바이너리 전체를 여러 번 해시하며, 그 시간의 대부분이 의존 crate(SHA-256·YAML·JSON schema·정규식) 안. 작업 공간 crate는 최적화 없이 유지해 수정 뒤 재빌드 시간 동일. 출시 빌드(release profile) 영향 없음
- 디버그 정보 분리: `[profile.dev] split-debuginfo = "unpacked"`. Linux의 `hive` 455MB → 194MB, 시험 바이너리 528MB → 237MB. macOS·Windows는 원래 같은 방식이라 변화 없음
- Rust 캐시 세대: `ci.yml`의 `RUST_CACHE_GENERATION`. `Swatinem/rust-cache`의 열쇠에는 `Cargo.toml`의 profile 설정이 들어가지 않으므로, profile을 바꿀 때 이 값도 변경. 값을 그대로 두면 옛 캐시가 정확히 일치해 새로 저장되지 않고, 작업마다 의존 crate 173개를 다시 빌드. `test_ci_pipeline.py`가 두 값을 함께 고정
- 의존 crate 캐시가 없는 첫 빌드: Windows `hive` 4.4–7.4분, Linux 3.3분(캐시가 있으면 1–2분). 의존 crate 판을 바꾼 PR은 `develop` push가 캐시를 저장할 때까지 모든 작업에서 이 시간 추가
- 옛 판마다 같은 확인을 되풀이하는 시험: 판마다 독립된 폴더를 쓰므로 프로세서 수만큼 동시에 실행(`scripts/qualify-project-predecessors.py`, `historical_project_upgrade.rs`, `test_upgrade_contract.py`의 옛 인계 양식, 사용량 모니터 복구 단계). 새로 추가하는 반복 시험도 같은 방식 권장
- Rust 캐시: `Swatinem/rust-cache`. 의존성만 저장, 작업 공간 crate는 매번 빌드. main·develop push만 저장, PR은 읽기만 해서 PR 캐시의 공용 캐시 밀어내기 방지
- PR의 컴파일 확인: `develop` push의 `rust` 작업이 저장한 캐시를 읽기만 함
- 작업 분할: 시험을 여러 작업에 나누고, 작업 안에서도 4개 프로세스로 동시 실행
- Windows 시험의 임시 폴더: `Conformance (Windows …)`와 `Platform unit tests`는 작업 드라이브의 `hive-tests` 폴더(`TEMP`·`TMP`) 사용. 기본 위치(C 드라이브)에서 같은 모듈 46초·61초, 작업 드라이브 30초(실행 51539100754). 시험이 끝나면 실패 때도 폴더를 지우고, 지워지지 않으면 작업 실패. `Platform smoke`는 짧은 경로 이름(`RUNNER~1`)을 쓰는 기본 위치 유지

전체 실행의 조각.

| 작업 | 조각 | 나누는 방법 |
| --- | ---: | --- |
| `Build hive (Linux)` | 1 | `hive`를 실행하는 Linux 적합성 작업이 쓸 실행 파일을 한 번 빌드 |
| `Conformance (Linux · contract)` | 4 | `scripts/test-lanes.py --shard`, 모듈 단위 |
| `Conformance (Linux · integration)` | 2 | 위와 동일 |
| `Conformance (Windows · upgrade and sync)` | 2 | 위와 동일 |
| `Rust (Linux full)` | 2 | `scripts/ci/cargo-shard-runner.py`, 시험 단위 |
| `Platform unit tests (windows-latest)` | 3 | 위와 동일 |
| `macOS checks` | 3 | 정적 분석과 계약 시험 1개, 단위 시험 2개 |

- 긴 모듈: 약 20초 길이의 조각으로 나눠 같은 작업 안에서 동시에 실행(`scripts/ci/unittest-shard.py`). 조각의 시험 수 합이 모듈 전체와 다르면 실패
- 누락 방지: `tests/conformance/release/test_ci_pipeline.py`가 전체 실행의 조각 합과 대장 전체를 비교하고, 병합 관문이 모든 작업을 기다리는지 확인
- `hive` 공유: `Build hive (Linux)`가 `scripts/ci/shared-hive.py pack`으로 결과물 `shared-hive`를 올리고, Linux 적합성 작업은 `install`로 `target/debug/hive`에 설치. 커밋(`GITHUB_SHA`)·운영체제·SHA-256 중 하나라도 다르면 설치 거부. 올리기 5초, 내려받기와 확인 6초.
- Windows 적합성 작업 2개와 운영체제 간 이전 작업은 작업마다 빌드. Windows는 공유로 줄어드는 시간보다 빌드 작업을 기다리는 시간이 길고, 이전 작업은 기능 선택(`--all-features` 없음)이 다른 `hive` 사용
- 시험별 시간: `scripts/test-lanes.py`가 묶음마다 가장 느린 시험 30개를 출력 끝(`+ slowest tests:`)과 실행 기록의 `slowest_tests`에 기록
- 동시 작업 수: 전체 실행의 첫 작업 15개(macOS 3개 포함), `Build hive (Linux)`가 끝난 뒤 Linux 적합성 9개. GitHub 무료 계정의 동시 실행 한도는 20개, 그중 macOS 5개. 시험판 제작의 macOS 작업 2개와 전체 실행의 3개를 합쳐 한도와 동일하며 `test_ci_pipeline.py`가 합계 확인. 여러 PR의 CI가 겹치면 한도를 넘는 작업은 대기(2026-12-24, 작업마다 5–55분 대기 관찰)

## 실행기 미할당 재실행

- `.github/workflows/ci-runner-retry.yml`: CI 실행 종료 뒤 `scripts/ci/retry-runner-loss.py` 실행
- 재실행 조건: `The job was not acquired by Runner` 주석이 붙은 취소 작업 존재, 실제 실패·시간 초과·다른 이유의 취소 없음, 같은 브랜치의 더 새 실행 없음, 시도 3회 미만
- 관문 작업의 실패: 다른 작업 결과의 반영이므로 판정에서 제외
- `workflow_run` 작업 파일은 기본 브랜치(main)의 사본만 실행. main 반영 전까지 미작동

## 측정 근거

| 항목 | 이전 | 이후 |
| --- | ---: | ---: |
| Linux Rust 전체 시험, 로컬 4코어 `cargo test` | 측정 안 함(CI 37.3분) | 5.8분 |
| 같은 시험, 로컬 4코어 nextest | 17.8분 | 4.5분 |
| 가장 느린 시험 `activation_phase_recovery_preserves_one_registration_and_start` | 943초 | 164초 |

CI 작업별 시간: PR 설명과 [계획](../archive/plans/ci-speed-up.md)의 결과 절.
