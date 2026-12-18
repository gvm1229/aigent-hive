# CI 시간 단축과 취소 낭비 감소

- 기준: 2026-12-18 유지관리자 요청(cloud 조정 세션 위임), 제품 버전 변경 없는 인프라 작업
- 범위: `.github/workflows/ci.yml`, 새 `.github/workflows/ci-runner-retry.yml`, `scripts/ci/`, `Cargo.toml`의 개발 빌드 설정, 관련 적합성 시험. 0.17.0 출시 기준 집계 대상 아님(`PLAN.md` Active fragments 미등록)
- 제외: `scripts/dev-check.py`·`scripts/check-human-documentation-style.py`·`scripts/test-artifacts.py`·`scripts/test-lanes.py`(묶음 A), `.github/workflows/update-matrix.yml`(묶음 C), 출시 작업 파일
- 승인: 작업 브랜치 `build/ci-speed-up` push, `develop` 대상 PR 생성. 병합은 조정 세션 담당
- 완료 조건: PR CI 초록, 이전·이후 전체 시간과 작업별 시간 기록, 필수 검사 이름 유지
- 운영 안내: [CI 구성과 속도](../guides/ci-pipeline.md)

## 측정 근거

기준 실행: CI 50149003127(PR #368), 전체 약 49분(macOS 이전 생성 작업의 실행기 대기 43분 포함).

| 작업 | 시간 | 내역 |
| --- | ---: | --- |
| Rust (Linux full) | 38.8분 | `cargo test` 37.3분 중 빌드 1.7분, `hive-cli` 단위 시험 1,719개 31.1분 |
| Platform smoke (windows-latest) | 32.2분 | 마지막 단위 시험 단계 20.8분 |
| Conformance (Windows · upgrade and sync) | 22.0분 | 시험 82개 18.9분, 그중 `test_project_lifecycle` 약 3분의 2 |
| Platform smoke (macos-latest) | 18.7분 | 마지막 단위 시험 단계 12.0분 |

- 근본 원인: 사용량 감시 활성화 시험이 실행마다 현재 실행 파일(디버그 시험 바이너리 452MB)을 읽어 SHA-256 계산(`crates/hive-cli/src/usage_monitor/upgrade.rs`의 `stage_bytes`). 최적화 없는 `sha2`에서 시험 하나 943초
- 로컬 4코어 측정(같은 소스): `sha2`만 `opt-level = 3`으로 바꾼 뒤 70초 시험 11.5초, 943초 시험 164초, Linux 전체 `cargo test` 5.8분
- 기존 캐시 키 `hashFiles('Cargo.lock')`: 적중 시 저장 생략, 작업 공간 crate의 낡은 산출물 고정
- 최근 CI 100회: 성공 16, 실패 17, 취소 65. 취소 대부분은 같은 PR 새 push의 의도된 취소. macOS 작업의 `The job was not acquired by Runner of type hosted even after multiple attempts`(약 15분 대기 뒤 취소)와 사람의 수동 취소·재실행 확인

## 결정

1. 개발·시험 빌드의 `sha2` 최적화: `[profile.dev.package.sha2] opt-level = 3`. 시험 의미·출시 바이너리 변화 없음. Linux·Windows·macOS 단위 시험과 디버그 `hive`를 쓰는 적합성 lane 모두 단축
2. nextest·Rust 분할 보류: 원인 수정 뒤 `cargo test` 5.8분, nextest 4.5분. 1.3분 차이에 비해 새 도구·작업 이름 변경 부담이 큼. 기존 `cargo test` 계약과 작업 이름 유지
3. 캐시: `Swatinem/rust-cache`(의존성만 저장). 저장은 main·develop push만, PR은 읽기 전용. 행렬 작업은 한 칸만 저장
4. Windows 적합성: `scripts/ci/unittest-shard.py`로 시험 id 정렬 뒤 2개 작업 순환 배정. 모듈 단위 분할은 `test_project_lifecycle` 편중으로 불균형
5. 경로 분류: `scripts/ci/classify-changes.py`가 `scope`와 `platform` 출력. Windows·macOS 작업은 `platform=full`일 때만 실행. Linux 전용 목록에 모두 속한 변경만 생략, 목록 밖 새 경로는 항상 실행
6. 문서 판정 수정: `harness/`·`crates/`·`tests/fixtures/` 아래 Markdown과 crate가 읽는 Markdown은 제품 변경(기존 bash 판정의 누락 보정). 최근 병합 PR 59개 재판정 결과 `scope` 변화 0건, 제품 PR 47개 중 9개의 Windows·macOS 작업 생략
7. 병합 관문: 이름 `Protected merge gate` 유지. `platform=skip`이면 Windows·macOS 작업 결과가 `skipped`일 때만 통과
8. 실행기 손실 재시도: `ci-runner-retry.yml`(`workflow_run`)이 끝난 CI 실행 검사. 실행기 미할당 취소만 있고 실제 실패·다른 취소·새 실행이 없을 때 `rerun-failed-jobs`, 최대 2회. `workflow_run`은 기본 브랜치(main) 파일만 실행하므로 main 반영 뒤 적용
9. macOS 작업 추가 없음(무료 공개 저장소의 macOS 동시 실행기 부족)

## 작업 이름 변경

필수 검사는 main 규칙의 `Protected merge gate` 하나뿐, 변경 없음. 바뀐 작업 이름은 `Conformance (Windows · upgrade and sync)` → `Conformance (Windows · upgrade and sync · 1/2)`·`… · 2/2` 하나. 새 작업 파일의 작업 `Retry jobs that lost their runner`.

## 검증

- 로컬: `python -m unittest tests.conformance.release.test_ci_pipeline tests.conformance.release.test_update_migration tests.conformance.release.test_release_qualification_order tests.conformance.documentation.test_dev_check`, actionlint 1.7.12, 분할 실행기의 82개 시험 41·41 배정
- PR CI: 모든 작업 초록, 작업별 시간과 전체 시간 기록(PR 설명)
- 미증명: 재시도 작업 파일의 실제 동작(main 반영 전 실행 불가). 판정 함수는 실제 실행 50138293605·50075663542의 작업·주석 형태로 시험. 캐시 효과는 develop push 뒤 PR부터 반영

## 결과

PR 설명에 실행 번호와 함께 기록.
