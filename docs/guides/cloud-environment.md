# aigent-hive 클라우드 환경 설정

Hive 소스 저장소 전용 안내. `docs/`는 제품에 포함되지 않으므로 이 내용도 사용자 배포 대상 아님.

- 대상: Claude Code 클라우드 환경 `aigent-hive`
- 확인: 2026-11-30 클라우드 점검 세션(`docs/cloud-env-probe` 브랜치의 보고서). 값은 기록하지 않고 이름과 설정 여부만 확인

## 1. 기본 항목

| 항목 | 값 |
| --- | --- |
| 이름 | `aigent-hive` |
| 저장소 | `gvm1229/aigent-hive` |
| 기본 브랜치 주의 | 클라우드 세션은 저장소 기본 브랜치 `main`에서 시작. 0.17.0 작업은 `develop`이므로 세션 요청에 "`develop`에서 시작"을 명시하거나 아래 설정 스크립트 사용 |

## 2. 네트워크 접근

2026-11-30 점검에서 아래 주소 모두 접근 가능. 현재 설정 유지. 허용 목록을 직접 관리하는 방식으로 바꾸면 아래 주소 필요.

| 주소 | 용도 |
| --- | --- |
| `github.com`, `api.github.com`, `codeload.github.com`, `objects.githubusercontent.com` | Git, `gh`, 릴리스 자산 |
| `index.crates.io`, `static.crates.io`, `static.rust-lang.org` | Rust 의존성과 도구 |
| `registry.npmjs.org`, `unpkg.com` | npm 패키지 확인, 설치 스크립트 시험 |
| `pypi.org`, `files.pythonhosted.org` | PyYAML 등 Python 시험 의존성 |
| `discord.com` | Hive Discord 봇(OV170-005·053·008 확인) |

## 3. 환경 변수

| 이름 | 값 | 필요 여부 |
| --- | --- | --- |
| `HIVE_DISCORD_BOT_TOKEN` | Agent-General 봇 토큰 | Discord 확인(OV170-005·053·008)에만 필요. 다른 작업은 없어도 됨 |

- 삭제: `HIVE_DISCORD_WEBHOOK_URL`. Hive가 봇 하나로 통일되어(PR #141) 더 이상 사용 안 함
- 불필요: GitHub 토큰(클라우드 하네스가 `GH_TOKEN`·`GITHUB_TOKEN` 제공), 출시 비밀(아래 4절)

## 4. 클라우드 환경에 넣지 않는 소스 저장소 비밀

GitHub 저장소 설정(Settings → Secrets and variables → Actions)에만 보관. CI가 사용하고 클라우드 세션에는 필요 없음.

| 이름 | 종류 | 용도 |
| --- | --- | --- |
| `RELEASE_APP_PRIVATE_KEY` | secret | 출시 워크플로의 GitHub App 인증 |
| `UPSTREAM_SYNC_TOKEN` | secret | Upstream sync 워크플로 |
| `AIGENT_HIVE_RELEASE_DISCORD_WEBHOOK_URL` | secret | 출시 소식 Discord 게시(소스 저장소 CI 전용, 제품과 무관) |
| `AIGENT_HIVE_SUBSCRIBER_APPROVAL` | variable | 출시 소식 구독 승인 값 |

## 5. 설정 스크립트(선택)

첫 `cargo build`가 약 73초. 아래 스크립트로 의존성 내려받기를 컨테이너 준비 단계로 이동.

```bash
#!/usr/bin/env bash
set -euo pipefail
cd "${CLAUDE_PROJECT_DIR:-$PWD}"
git fetch --quiet origin develop
cargo fetch --locked
```

- 미검증: 설정 스크립트의 실행 폴더. 저장소 밖에서 실행되면 `cd` 경로를 저장소 위치로 수정
- 도구 설치 불필요: Rust 1.97(`rust-toolchain.toml`의 stable, clippy·rustfmt 포함), Python 3.13과 PyYAML, Node 22·npm, `gh`, `jq`, `unzip` 모두 기본 이미지에 있음

## 6. 제품 사용자가 쓰는 환경 변수(참고)

제품 안내에 들어가는 이름. 소스 저장소 전용 아님.

| 이름 | 의미 |
| --- | --- |
| `HIVE_DISCORD_BOT_TOKEN` | Hive Discord 봇 토큰(고정 이름) |
| `HIVE_PROJECT_SYNC=off` | 프로젝트 자동 맞추기 끄기 |
| `HIVE_KNOWLEDGE_PROMPT_CONTEXT=off` | 요청마다 붙는 지식 자동 조회 끄기 |
| `HIVE_WORKSPACE_GUARD=off` | 세션 작업 폴더 훅 끄기 |
| `AIGENT_HIVE_PREFIX`, `AIGENT_HIVE_VERSION` | 직접 설치 스크립트의 설치 위치와 버전 |

`HIVE_TEST_*`, `*_INTERRUPT_AFTER`, `*_FAIL_AFTER` 같은 이름은 시험 전용이라 안내 대상 아님.
