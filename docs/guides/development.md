# Source 개발·검증

## 역할 구분

| Surface | Dependency |
| --- | --- |
| Consumer `hive` runtime | Native Rust binary |
| npm install channel | Node.js·npm |
| Direct install channel | Unix shell 또는 Windows PowerShell 5.1·`cmd.exe` |
| Source development | Rust stable, Python 3.13 conformance environment |
| Windows source workflow | PowerShell 7 LTS |
| Template authoring·parity | Copier 9.17.0 |

Consumer runtime의 Python·Copier·Node.js·PowerShell 7 dependency 없음.

## 기술 stack

| 기술 | 사용 범위 |
| --- | --- |
| Rust stable, Edition 2021 | Cross-platform CLI와 safety boundary |
| Cargo workspace | 6개 crate build·test·lint |
| Markdown | Knowledge·plan·role·run·human guidance 정본 |
| YAML·TOML | Setup answer·typed config·approval·ownership |
| JSON Schema 2020-12 | Provider-neutral machine contract |
| SQLite FTS5 | 재생성 가능한 local search projection |
| Python 3.13 | Schema·Copier·black-box conformance |
| Copier 9.17.0 | Authoring-time template parity |
| GitHub Actions | Linux·macOS·Windows CI와 release qualification |

## Rust dependency

정확한 pin 정본: [`Cargo.toml`](../../Cargo.toml)과 [`Cargo.lock`](../../Cargo.lock).

| Dependency | 역할 |
| --- | --- |
| `cap-std`, `cap-primitives`, `cap-fs-ext` `4.0.2` | Filesystem capability·no-follow identity |
| `tempfile` `3.27.0` | 충돌 방지 staging·activation temp |
| `rusqlite` `0.40.1` + bundled | Portable FTS5·serialized disposable index |
| `jsonschema` `0.48.5` | Setup·capability·hook contract |
| `serde` family | Typed config·projection |
| `encoding_rs` `0.8.35` | 다른 인코딩으로 저장된 전역 지침 읽기 |
| `serde_json_canonicalizer` `0.3.2` | RFC 8785 evidence bytes |
| `sha2` `0.11.0` | Content·identity digest |
| `ed25519-dalek` `3.0.0` | Strict detached signature verification only |

Model provider SDK·network model client dependency 없음.

## Python·template dependency

정확한 pin 정본:

- [`requirements-conformance.txt`](../../requirements-conformance.txt)
- [`copier.yml`](../../copier.yml)
- [`rust-toolchain.toml`](../../rust-toolchain.toml)

| Dependency | 역할 |
| --- | --- |
| `copier==9.17.0` | Template fixture |
| `jsonschema[format]==4.25.1` | Schema meta·instance validation |
| `PyYAML==6.0.2` | YAML fixture |
| Rust `stable` + `rustfmt` + `clippy` | Build·format·lint·test |

## 빠른 검증

push 전마다 먼저 실행:

```console
python scripts/dev-check.py quick
python scripts/dev-check.py quick --base origin/develop
```

- 목표 1–3분, 첫 실패에서 중단. Linux cloud 컨테이너와 Windows 공통, 추가 Python 패키지 불필요(`cargo`만 필요)
- 순서: `cargo fmt --all --check` → 계획 상태 → Markdown 링크 → 상태 등록 → 동봉 Skill 지문 → 계산값(`docs/facts` 지문·계획 집계) → 바뀐 파일 문체 검사
- Skill 지문과 계산값은 HEAD 커밋 기준(push 대상 바이트). 나머지는 작업 트리 기준, 커밋 안 된 변경이 있으면 경고 한 줄
- 문체 검사는 `--base`(기본 `origin/develop`)와의 분기점 이후 바뀐 파일과 추적 안 된 새 파일만. 전체 검사는 CI의 `--all`
- CI 대체 아님, git 훅 자동 설치 없음. 기준 ref가 오래되었으면 먼저 `git fetch origin develop`

```console
python scripts/check-human-documentation-style.py --changed --base origin/develop
python scripts/check-human-documentation-style.py --all --output json
```

전체 검사:

```console
python scripts/dev-check.py rust
python scripts/dev-check.py python
python scripts/dev-check.py pre-push
python scripts/dev-check.py rust test -p hive-core
python scripts/dev-check.py python tests.conformance.contracts.test_run_role_contracts -v
```

`dev-check.py`: caller environment mutation 없는 wrapper. Rust toolchain은 `PATH`와
rustup stable에서 탐색. Python conformance는 `uv` isolated environment와 exact
requirements 사용.

## 직접 명령

```console
cargo build --workspace --all-targets --all-features --locked
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo test --workspace --all-targets --all-features --locked
python -m unittest discover -s tests/conformance -v
```

CLI 선택지 등록 시험은 파서 원본의 `"--…"` 문자열을 시험 코드까지 모두 검사. 새 Hive 선택지는
`cli_help.rs` 명령 목록에, git 같은 다른 프로그램의 인자는 `cli_help/tests.rs`의 `SOURCES`
무시 목록에 추가. 도움말을 바꾸면 `HIVE_WRITE_HELP_SNAPSHOT=1 cargo test -p hive-cli help_fits_eighty`로
`help.snap` 재생성.

로컬 lane 실행 주의:

- `python scripts/test-lanes.py --lane <lane> </dev/null`처럼 표준 입력 닫기. 닫지 않으면 branch-policy 시험이 입력 대기로 멈춤
- lane은 checkout 안의 `target/debug/hive` 고정 경로 사용. 다른 `CARGO_TARGET_DIR` 사용 시 실행 파일 복사(심볼릭 링크 거부)
- `cli_help.rs`에 등록한 모든 명령은 `harness/subfunctions.toml`에 담당 하위 기능 필요(`notice.rs` 시험). 바꾼 뒤 `scripts/generate-subfunctions.py`로 재생성
- 인용된 원본을 고쳐도 PR에서 `docs/facts`의 `repo:<경로>#sha256:` 지문 갱신 금지. 본문이 여전히 맞는지만 확인([규칙](../facts/README.md#지문-갱신))
- 큰 원본은 파일 전체 대신 인용 구획만 지문: `repo:<경로>#fn:<Rust 함수 이름>#sha256:` 또는 `repo:<경로>#heading:<Markdown 제목>#sha256:`. 구획 규칙은 `scripts/source_section.py` 머리말, Rust 쪽은 `crates/hive-wiki/src/source.rs`의 같은 규칙. 이름이 둘 이상이면 실패. 새 페이지의 지문 계산: `python3 scripts/repin-fact-sources.py <사실 페이지...>`(작업 트리 기준)
- 클라우드 컨테이너의 contract lane은 Copier 부재·root 실행·Windows 전용 시험 때문에 변경과 무관한 실패 다수. 판단 전 develop 기준 결과와 비교
- `usage_monitor::activation::runner::tests::activation_phase_recovery_preserves_one_registration_and_start`: 클라우드 컨테이너에서 20분 넘게 멈추던 시험(2026-12-18). 의존 crate 최적화와 단계 동시 실행 뒤 약 24초에 완료(2026-12-24, OV170-288). 건너뛰기 불필요
- 클라우드 세션의 개인정보 보호 장치는 `scripts/branch-policy.py`를 이름으로 부르는 명령을 거부(2026-12-24). 훅 설치 불가로 `dev-check.py quick`의 첫 단계 실패. `CI=1 python scripts/dev-check.py quick`은 그 단계만 생략. 커밋 작성자는 `git log -1 --format='%an <%ae> | %cn <%ce>'`로 직접 확인, 브랜치 이름과 커밋 규칙은 GitHub의 `Branch policy` 작업 결과로 확인
- 대상 브랜치와 충돌한 PR: GitHub의 `pull_request` 작업 미시작. `CI` 실행 없이 `Branch policy`의 push 실행만 보이면 `gh api repos/<owner>/<repo>/pulls/<번호>`의 `mergeable_state` 확인, `dirty`이면 대상 브랜치 병합 뒤 push
- Python lane의 클라우드 컨테이너 실패 8건(2026-12-24): Copier 부재 5건(`test_role_projection_parity`), root 실행 2건(`test_cli_exit_contract`·`test_run_role_contracts`의 권한 시험), `jsonschema[format]` 부재 1건(`test_judge_contracts`)
- `cargo test` 실행 중에는 `dev-check.py`·`check-markdown-links.py`가 시험이 만든 `crates/hive-cli/.tmp*` 임시 파일 때문에 실패. 시험이 끝난 뒤 실행
- 클라우드 컨테이너의 Rust가 CI의 stable보다 오래되면 `cargo build`가 불안정 기능 오류(E0658)로 멈춤. `rustup update stable --no-self-update` 뒤 빌드
- 클라우드 컨테이너의 HTTPS 프록시 인증서를 `hive`가 믿지 않아 `hive update`의 npm 조회가 `invalid peer certificate: UnknownIssuer`로 실패(`SSL_CERT_FILE` 무시). GitHub 실행기·실제 PC에는 없는 제약
- 옛 릴리스 태그가 없는 clone에서는 `tests/conformance/release`의 `test_historical_project_bases`·`test_project_base_coverage` 6건이 변경과 무관하게 실패
- 클라우드 컨테이너에서는 systemd 사용자 세션 시작 불가(PID 1이 systemd가 아니고 cgroup v1만 있어 `systemd --user`가 바로 종료). macOS·Linux 사용량 모니터의 켜기·끄기는 `python tests/fixtures/interactive-cli/unix-monitor-ci.py stand-in`(대역 `systemctl`)으로 확인하고, 실제 서비스 관리자는 CI의 `real` 단계에 의존(2026-12-24, OV170-232)
- Linux 디버그 빌드 `target/debug/hive`는 약 400 MB로 모니터 사본 한도 128 MiB 초과. 그대로 켜면 `hive usage monitor status`가 `artifact exceeds 134217728 bytes`로 모니터를 확인하지 못함. `strip -S`로 디버그 정보를 뺀 사본 사용(위 대본이 자동 처리)
- `sysinfo`의 `ProcessesToUpdate::Some`에 같은 PID를 두 번 넣으면 그 프로세스가 결과에서 빠짐(0.39.6). 목록에서 중복 제거
- macOS의 정적 분석, 계약 시험, 단위 시험은 전체 실행의 `macOS checks` 작업(인텔 맥) 담당. 설정 화면, 옛 판 갱신, 삭제는 `macos-hosted-checks.yml` 담당이며 `test/macos-hosted/<이름>` 브랜치를 올리면 시작. `ci.yml`의 애플 실리콘 작업은 `test_ci_pipeline.py`가 금지
- 클라우드 세션의 개인정보 보호 장치가 브랜치 정책 스크립트의 직접 실행을 거부하는 경우(2026-12-24 확인): 커밋 훅 설치 불가, `dev-check.py quick`은 첫 단계에서 중단. 나머지 단계는 `CI=1 python scripts/dev-check.py quick`으로 실행하고, 작성자·커밋 메시지는 `git log`로 직접 확인. 커밋 검사는 PR의 CI 담당
- `cargo build` 출력을 `tail`로 넘기면 종료 코드가 `tail`의 값. 빌드 성공 여부는 `cargo`의 종료 코드로 확인

- 클라우드 세션은 GitHub Actions 묶음(artifact) 내려받기 불가(저장소 호스트가 허용 목록 밖). 갱신 행렬 영수증 대신 작업 기록(`gh api repos/<소유자>/<저장소>/actions/jobs/<번호>/logs`)의 실행별 한 줄과 판정 작업의 요약 표로 진단
- 갱신 행렬을 `test-release` 범위로 시작하는 방법(`request.py --start-nightly`는 `nightly`만): 요청 파일 `.github/update-matrix-request.json` 하나만 더한 커밋을 `test/update-matrix-run/<이름>`으로 푸시. 같은 시험판의 `nightly`는 표시 묶음이 생긴 뒤 조용히 건너뜀

## Claude Code 클라우드 세션 권한

[`.claude/settings.json`](../../.claude/settings.json): 이 저장소만 연 Claude Code 세션의 공용 권한 설정.
`cargo`·`python`·`uv`·`git`·`gh api` 명령은 확인 없이 실행, `git push --force`와 `claude -p`는 거부.
프로젝트 설정의 `defaultMode: "auto"`는 Claude Code가 무시하므로 미기재. 세션 시작 시 입력창 옆 권한 선택에서 Auto 직접 선택.
개인 설정은 추적하지 않는 `.claude/settings.local.json`에 기록.

## Local developer binary

공개 npm 시험판 없이 현재 source를 확인할 때:

```console
scripts/dev-install.sh --sandbox
./target/release/hive -v
```

출력은 공개 시험판과 구분되는 `AIgent Hive vX.Y.Z-dev · local developer build (built
YYYY-MM-DD)` 형식. 개발 실행 파일은 별도 시험 폴더와 `--user-root`에서 사용. 실제 사용자
환경의 시험은 npm으로 배포한 번호 시험판 사용, 이후 일반 `hive update`로 정식판 전환.

`--global`은 빌드·파일 변경 전에 거부. 과거 감시 배포 보조 스크립트도 입력 처리 전에
거부. `--rollback`은 과거 실행 파일만 복원하므로 사용자용 Hive 파일까지 바뀐 설치의
전체 원복으로 취급 금지. [무삭제 복구 절차와 실제 확인](../research/developer-install-recovery.md) 참조.
소스에서 직접 만든 Hive로는 실제 설치 불가. 실제 설치는 npm이나 설치 스크립트로 받은 공개판 사용.
공개되지 않은 빌드는 실제 사용자 폴더를 바꾸는 명령을 종료 코드 3으로 거부. `--user-root`와
`HOME`·`USERPROFILE`·`APPDATA`·`LOCALAPPDATA`를 모두 임시 폴더로 지정한 뒤 사용. Python에서는
`scripts/isolated_home.py`의 `guarded()` 사용. [보호 규칙](../research/overhaul/OV170-323.md) 참조.
개발 빌드 확인만으로 실제 사용자의 지식·설정·실행 기록·프로젝트 `.hive` 변경 금지.

## CLI 진단 예시

```console
cargo run -p hive-cli -- doctor
cargo run -p hive-cli -- check-target /path/to/consumer-project
cargo run -p hive-cli -- index rebuild --target /path/to/consumer-project --output json
cargo run -p hive-cli -- knowledge query --target /path/to/consumer-project --text "search terms" --output json
```

앞의 두 명령은 읽기 전용이라 바로 실행 가능. 뒤의 두 명령은 홈과 앱 자료 폴더를 임시 폴더로 지정한 셸에서만 실행.

## Verification tier

1. Work loop: 변경 crate와 직접 관련 Python test
2. Pre-commit: nearest black-box·schema·static regression
3. Pre-push: full Rust workspace와 full Python conformance
4. Release: clean clone, 모든 target, installer·recovery·provenance·publication gate

Git 절차: [Commit rule](commit-rules.md) · [Branch rule](branching-rules.md).
