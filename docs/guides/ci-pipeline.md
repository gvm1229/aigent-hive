# CI 구성과 속도

`.github/workflows/ci.yml`의 작업 구성, 변경 분류, 시간 측정 근거. 결정 기록: [CI 속도 계획](../plans/active/0.17.0-ci-speed.md), [이전 단축 계획](../archive/plans/ci-speed-up.md).

## 변경 분류

`Classify tracked change risk` 작업이 `scripts/ci/classify-changes.py`로 두 값 출력.

| 값 | 의미 |
| --- | --- |
| `scope=documentation` | 빌드가 읽지 않는 사람용 문서만 변경. 문서 lane만 실행 |
| `scope=product` | 그 밖의 변경. Linux Rust·적합성·Copier 실행 |
| `platform=full` | Windows 작업과 운영체제 간 이전 실행(`Conformance (Windows …)`, `Platform smoke`, `Platform unit tests`, `Transfer …`) |
| `platform=skip` | 모든 제품 경로가 분류기의 Linux 전용 목록에 속할 때만 생략 |

- push(main·develop): 항상 `product`·`full`
- 제품 Markdown: `harness/`·`crates/`·`vendor/`·`tests/fixtures/`·`schemas/`·`packaging/` 아래 파일과 crate가 `include_str!`·`include_bytes!`로 읽는 파일
- Linux 전용 목록: `.agents/`·`docs/`·`website/`, `ci.yml` 밖의 작업 파일, 검사·출시용 스크립트, Windows CI와 맥 검사에서 실행하지 않는 Python 적합성 시험
- 목록 밖 새 경로: 항상 `full`. 새 스크립트·시험을 Windows CI에서 실행하지 않는다면 목록 추가와 `tests/conformance/release/test_ci_pipeline.py` 시험 추가 필요

## 병합 관문

필수 검사 `Protected merge gate`(main 규칙) 하나. 판정:

- `documentation`: 문서 lane 성공 필요
- `product`: Rust·Linux 적합성·Copier 성공 필요
- `full`: Windows 작업 성공 필요
- `skip`: Windows 작업 결과가 모두 `skipped`일 때만 통과. 생략 대상 작업의 실행·실패·취소는 관문 실패

## macOS 검사

GitHub의 Apple 실리콘 실행기 부족으로 몇 시간씩 대기한 뒤 2026-12-23에 일상 CI에서 제외. 병합에 맥 결과 불필요.

| 검사 | 실행 장소 | 시점 |
| --- | --- | --- |
| 단위 시험, 정적 분석, 갱신 계약, 운영체제 간 이전 | 유지관리자의 맥, `python3 scripts/mac-local-checks.py` | 유지관리자가 맥 세션을 연 때 |
| 출시용 애플 실리콘 파일의 실행 | 유지관리자의 맥, `python3 scripts/mac-local-checks.py --candidate-run <실행 번호>` | 정식판 전, 후보마다 |
| 설정 화면, 옛 판 갱신, 삭제 | GitHub, `macos-hosted-checks.yml` | 정식판 전 |

- 출시용 애플 실리콘 파일은 GitHub의 인텔 맥에서 제작(2026-12-23 유지관리자 결정, 시험 빌드 통과). GitHub 출처 증명 유지, 실행 확인만 맥 로컬
- 설정 화면·옛 판 갱신·삭제 시험은 사용자 설치를 바꾸므로 일회용 GitHub 컴퓨터에서만 실행
- 규칙과 정식판 조건: [로컬 검사 지침](../../.agents/directives/references/local-ci.md)

## 속도 요인

- 시험 빌드의 `sha2`: `Cargo.toml`의 `[profile.dev.package.sha2] opt-level = 3`. 시험이 400MB가 넘는 디버그 시험 바이너리 전체를 여러 번 해시하므로 최적화 없는 SHA-256에서 시험 하나에 최대 15분. 출시 빌드(release profile) 영향 없음
- Rust 캐시: `Swatinem/rust-cache`. 의존성만 저장, 작업 공간 crate는 매번 빌드. main·develop push만 저장, PR은 읽기만 해서 PR 캐시의 공용 캐시 밀어내기 방지
- 작업 분할: 시험을 여러 작업에 나누고, 작업 안에서도 4개 프로세스로 동시 실행

| 작업 | 조각 | 나누는 방법 |
| --- | ---: | --- |
| `Conformance (Linux · contract)` | 4 | `scripts/test-lanes.py --shard`, 모듈 단위 |
| `Conformance (Linux · integration)` | 2 | 위와 동일 |
| `Conformance (Windows · upgrade and sync)` | 2 | 위와 동일 |
| `Rust (Linux full)` | 2 | `scripts/ci/cargo-shard-runner.py`, 시험 단위 |
| `Platform unit tests (windows-latest)` | 3 | 위와 동일 |

- 긴 모듈: 약 20초 길이의 조각으로 나눠 같은 작업 안에서 동시에 실행(`scripts/ci/unittest-shard.py`). 조각의 시험 수 합이 모듈 전체와 다르면 실패
- 누락 방지: `tests/conformance/release/test_ci_pipeline.py`가 `ci.yml`의 조각 합과 대장 전체를 비교하고, 병합 관문이 모든 작업을 기다리는지 확인
- 동시 작업 수: 제품 변경의 첫 작업 20개. GitHub 무료 계정의 동시 실행 한도와 같은 값. 조각을 늘리면 대기가 생기므로 다른 조각을 줄여 합계 유지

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
