# 시험 lane

## 정본

- Python module 대장: `tests/conformance/lanes.toml`
- 실행기: `python scripts/test-lanes.py --list|--lane <name>|--all`
- 나눠 실행: `--shard K/N`은 모듈마다 한 조각에만 배정, `--jobs N`은 동시 실행 수(값이 없으면 CPU 수). 두 옵션이 없으면 모듈을 차례대로 실행
- 관련 시험만: `--related --base origin/develop`. 바뀐 파일과 연결된 모듈과 바뀐 crate의 Rust 시험([작업자의 관련 시험](ci-pipeline.md#작업자의-관련-시험))
- 분할 증명: `python scripts/test-lanes.py --check-shards 12`. 조각의 합이 전체와 다르거나 중복이면 실패
- 시험별 시간: `--shard`나 `--jobs`로 실행하면 묶음마다 가장 느린 시험 30개를 출력 끝과 실행 기록의 `slowest_tests`에 기록
- 모듈별 시간: `tests/conformance/lane-times.json`. 조각의 균형에만 사용, 오래된 값이어도 실행할 시험은 동일. 실행 기록의 `modules` 값으로 갱신
- Rust 단위 시험: `cargo test --workspace --all-targets --all-features --locked`
- Rust 정적 검사: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`

모든 Python `test_*.py`: 하나의 lane 배정. 누락·중복·존재하지 않는 module: 실행 전 실패.
새 module: 대장 배정과 owner·contract·release gate 기록 필수. `--related`로 고를 수 있게 `tests/conformance/test-links.json`에 읽는 경로도 기록([연결 표](ci-pipeline.md#연결-표)). 기존 시험 삭제: 대체 coverage·baseline·owner 승인 전 금지.
동시에 실행할 수 없는 module: 대장의 `serial` 목록에 추가. 나머지가 끝난 뒤 하나씩 실행하며 생략 없음.
현재 3개: `test_usage_control`, `test_source_draft_devlog`, `security.test_usage_monitor`. 몇 초의 제한 시간 자체를 확인하는 시험.

## 목적별 위치

| 경로 | 목적 |
| --- | --- |
| `tests/conformance/documentation/` | 문서·개발 검증 |
| `tests/conformance/security/` | 소유권·비밀·사용량 모니터 |
| `tests/conformance/contracts/` | CLI·setup·Skill·role·schema 계약 |
| `tests/conformance/integration/` | 설치·project·knowledge 수명주기 |
| `tests/conformance/release/` | package·update·publication |
| `tests/conformance/support/` | 공유 test helper |

## 분류와 Windows 기준 시간

| Lane | Owner | Contract | Release gate | Windows 시간 |
| --- | --- | --- | --- | ---: |
| documentation | documentation | 문서·개발 검증·개발 설치 | 예 | 1.47초 |
| security | platform-safety | guard·소유권 hostile | 예 | 89.41초 |
| contract | harness-core | CLI·setup·Skill·projection·role | 예 | 356.39초 |
| integration | consumer-lifecycle | user setup·knowledge·project lifecycle | 예 | 198.81초 |
| release | release-engineering | package·update·discovery | 예 | 39.59초 |

2026-08-20 Windows measured Python lane 합계: 685.67초. CI lane matrix의 Python test body
critical path: 356.39초, 순차 실행 대비 48.0% 단축 모델. checkout·dependency·CLI build 시간: 각 matrix job의
별도 기록 대상.

## Fixture 경계

- repository 안의 disposable consumer fixture: `tests/work/<suite>-<random>`
- `tests/work/`: Git ignore, 정상 종료 cleanup 대상
- host·filesystem hostile Rust unit fixture: OS temporary directory 유지, repository tree 생성 0건
- Run lifecycle: tracked test 인접 임시 디렉터리 생성 금지

## 결과와 정리

- 실행 기록: [`../../tests/results/README.md`](../../tests/results/README.md)
- 일반 실행: `python scripts/test-artifacts.py run --purpose "시험 목적" --path target/debug --command python scripts/test-lanes.py --lane <name>`
- 결과 기록의 Git 보존·명시 검토 뒤에만 `python scripts/test-artifacts.py cleanup --path <exact-path> --apply` 사용
- 진행 중·72시간 안의 구체적 재사용·실패 재현·원본 근거는 보존. 기간 만료만으로 자동 삭제 없음
- 시험 자식 프로세스의 기본 `CARGO_INCREMENTAL=0`: 수정마다 쌓이는 Rust 중간 파일 억제, 명시 설정 보존
- 검사별 별도 빌드 폴더 생성 제외, 공통 빌드 폴더 재사용과 완료 결과 커밋 뒤 같은 작업에서 정리
- [매일 정리](test-cleanup.md): 관리 대상 합계 20GiB 초과·미검토·기한 만료 점검
- 불안정 시험: 같은 컴퓨터의 이전 실행 기록 중 같은 시작 소스 지문에서 같은 명령 또는 같은 lane이 실패했으면 이번 통과 기록에 `flaky` 항목과 `## 불안정 시험` 절 추가, 결과 색인에 `passed (flaky)`. 통과·실패 판정과 종료 코드 불변
- CI 재실행 job(`GITHUB_RUN_ATTEMPT` 2 이상)은 이전 기록이 다른 runner에 있어 `ci_run_attempt` 번호만 기록
- lane 실행 기록의 각 lane에 `status`(`passed`·`failed`), 실패 lane도 기록에 보존

## CI

- `rust`: format·Clippy·workspace Rust unit
- `conformance`: lane과 조각의 matrix. 조각 구성은 [CI 구성과 속도](ci-pipeline.md)
- `copier`: Copier render·schema·문서 gate

설치 product usage monitor 회귀: `contracts/test_usage_control.py`에서 configured project,
`hive-source.json` source workspace, non-Hive folder 대상 분류 검증.
