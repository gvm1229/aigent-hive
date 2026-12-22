# aigent-hive 클라우드 환경 설정

소스 저장소 전용 안내(`docs/` 폴더는 제품 배포 대상 밖)

목표: Claude Code 클라우드 세션에서 Hive 소스를 빌드·시험하고, Discord 봇 확인(OV170-005·053·008)까지 실행.
기준: 2026-11-30 클라우드 점검(값 미기록, 이름과 설정 여부만 확인).

## 작동 원리

각 세션의 흐름: 새 Linux 컴퓨터 시작 → GitHub에서 저장소 받기 → 설정 스크립트 실행 → Claude 작업 → 결과를 브랜치에 push → 컴퓨터 종료.
저장소 기본 브랜치가 `main`이라 세션은 `main`에서 시작. 0.17.0 작업은 `develop`.

## 한 번만 하는 준비

설정 위치: [claude.ai/code](https://claude.ai/code) → 환경 `aigent-hive` → 편집.

### 1. 이름

```
aigent-hive
```

### 2. 네트워크

현재 설정 유지(점검에서 필요한 주소 모두 접근 가능). **Limited**로 바꿀 때만 Allowed domains에 아래를 한 줄에 하나씩 추가.

```
github.com
api.github.com
codeload.github.com
objects.githubusercontent.com
index.crates.io
static.crates.io
static.rust-lang.org
registry.npmjs.org
unpkg.com
pypi.org
files.pythonhosted.org
discord.com
```

### 3. 환경 변수

하나만 필요. 이름:

```
HIVE_DISCORD_BOT_TOKEN
```

값: Agent-General 봇 토큰. 이미 설정되어 있으면 그대로 유지.

- 토큰 위치: Claude Code Discord 플러그인이 같은 봇을 쓰면 `C:\Users\hojin\.claude\channels\discord\.env`의 `DISCORD_BOT_TOKEN=` 뒤 값. 아니면 [Discord 개발자 포털](https://discord.com/developers/applications) → Agent-General → Bot → Reset Token(기존 토큰 즉시 무효, 플러그인도 `/discord:configure <새 토큰>`으로 갱신)
- 삭제할 변수(더 이상 사용 안 함):

```
HIVE_DISCORD_WEBHOOK_URL
```

- network secret 방식(프록시가 `Authorization` 헤더를 붙이는 방식)은 Hive 미지원. Hive는 환경 변수 `HIVE_DISCORD_BOT_TOKEN`을 직접 사용
- GitHub 토큰 불필요. 클라우드가 `GH_TOKEN`·`GITHUB_TOKEN`을 자동 제공

### 4. 설정 스크립트(선택)

첫 `cargo build` 약 73초를 컨테이너 준비 단계로 이동.

```bash
if [ -d aigent-hive ]; then
  cd aigent-hive
  git fetch --quiet origin develop
  cargo fetch --locked
fi
```

- 스크립트는 저장소 안이 아니라 저장소를 담은 폴더에서 시작하고 `CLAUDE_PROJECT_DIR`은 비어 있음. 예전 첫 줄 `cd "${CLAUDE_PROJECT_DIR:-$PWD}"`는 저장소 밖에서 `git fetch`를 실행해 실패(종료 코드 128, 2026-12-18 확인)
- 도구 설치 불필요: Rust 1.97(clippy·rustfmt 포함), Python 3.13·PyYAML, Node 22·npm, `gh`, `jq`, `unzip` 기본 포함

### 5. 세션 시작할 때

0.17.0 작업은 요청 첫 줄에 아래 문장 추가.

```
develop 브랜치에서 시작.
```

## 클라우드 환경에 넣지 않는 값

GitHub 저장소 설정(Settings → Secrets and variables → Actions)에만 보관. 설정 완료 상태, 할 일 없음.

| 이름 | 종류 | 용도 |
| --- | --- | --- |
| `RELEASE_APP_PRIVATE_KEY` | secret | 출시 워크플로의 GitHub App 인증 |
| `UPSTREAM_SYNC_TOKEN` | secret | Upstream sync 워크플로 |
| `AIGENT_HIVE_RELEASE_DISCORD_WEBHOOK_URL` | secret | 이 저장소의 출시 소식 Discord 게시(제품과 무관) |
| `AIGENT_HIVE_SUBSCRIBER_APPROVAL` | variable | 출시 소식 구독 승인 값 |

## 참고: 제품 사용자가 쓰는 환경 변수

제품 안내 대상. 소스 저장소 전용 아님.

| 이름 | 의미 |
| --- | --- |
| `HIVE_DISCORD_BOT_TOKEN` | Hive Discord 봇 토큰(유일한 비밀, 고정 이름) |
| `HIVE_PROJECT_SYNC=off` | 프로젝트 자동 맞추기 끄기 |
| `HIVE_KNOWLEDGE_PROMPT_CONTEXT=off` | 요청마다 붙는 지식 자동 조회와 응답 언어 줄 끄기 |
| `HIVE_RULE_REMINDER=off` | 질문 직전·압축 뒤 규칙 상기와 응답 언어 줄 끄기 |
| `HIVE_WORKSPACE_GUARD=off` | 세션 작업 폴더 훅 끄기 |
| `AIGENT_HIVE_PREFIX`, `AIGENT_HIVE_VERSION` | 직접 설치 스크립트의 설치 위치와 버전 |

`HIVE_TEST_*`, `*_INTERRUPT_AFTER`, `*_FAIL_AFTER`는 시험 전용.
