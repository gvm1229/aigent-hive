# 단위 시험의 호스트 프로그램 격리

0.17.0 제품 기준 밖의 시험 전용 작업. 제품 바이트 변경 없음(`#[cfg(test)]` 코드만).

## 목표

`cargo test`로 도는 `hive-cli` 단위 시험이 개발자 컴퓨터에 깔린 실제 `codex`·`claude`·`agy`를
찾거나 실행하지 않게 함. 시험 결과가 그 컴퓨터의 호스트 설치 상태에 따라 달라지지 않고,
실제 호스트 설정을 건드릴 위험도 없앰.

배경: `issue_407_defect_12_preserve_draft_accepts_an_installed_v1_setup`이 Codex가 깔린
Windows PC에서 실제 Codex marketplace를 조회해 실패함(PR #487에서 단언만 완화).

## 결정

- 격리 지점: `crates/hive-cli/src/usage.rs`의 `qualify_program`. 모든 실행 파일 조회
  (`SystemCommandRunner::qualify`, `usage/codex_native.rs`)가 이 함수를 거침.
- `#[cfg(test)]`에서 경로 구분자 없는 이름 `codex`·`claude`·`agy`는 PATH를 보지 않고
  `SensorError::Unavailable` 반환. 즉 CI처럼 "호스트 프로그램 없음" 상태로 고정.
- 명시 경로(가짜 실행 파일 fixture)는 그대로 허용. `cmd.exe`·`sh`·`git`·`npm` 등 다른
  이름도 그대로 둠.
- 기존 선례: `git_command`의 `#[cfg(test)]` 격리(OV170-091)와 같은 방식.
- 거절한 대안: 각 호출부에 runner 주입. 호출부가 20곳 넘고 변경이 커서 제외.

## 단계

1. `usage.rs`에 `#[cfg(test)] const UNIT_TEST_ISOLATED_PROGRAMS` 추가, `qualify_program`
   첫머리에서 확인.
2. `usage.rs` 시험 추가: `SystemCommandRunner.qualify("codex"|"claude"|"agy")`가
   `Unavailable`. 명시 경로 조회는 계속 성공.
3. `user_setup/setup_engine/update.rs`의 결함 12 시험 단언 재축소. 격리 뒤에는
   `executable is unavailable`만 허용.

## 검증

- `cargo test -p hive-cli --bin hive -- issue_407_defect_12`와 새 시험 통과
- `cargo test -p hive-cli --bin hive` 전체 통과(Codex 깔린 Windows PC)
- `cargo clippy -p hive-cli --all-targets -- -D warnings`, `python scripts/dev-check.py quick`

## 범위 밖

- `crates/hive-cli/tests/`의 통합 시험은 실제 `hive` 프로그램을 따로 실행하므로
  `#[cfg(test)]` 미적용. 이 작업의 대상 아님.
