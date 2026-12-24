# OV170 test.29 설치 뒤 실제 확인

- 기준일: 2026-12-24–25, 실행 장소: 유지관리자 Windows 11 PC(실제 설치 `0.17.0-test.29`)
- 호스트: Codex CLI 0.179.0, Claude Code 2.1.355
- 설치 자체의 결과: [test.29 게시와 이 PC 설치](OV170-test29-local.md)

## 방법과 제한

- Codex: 빈 Git 폴더에서 `codex exec`(GPT-6 Luna, low, 읽기 전용) 2회
- Claude Code의 새 세션 확인은 미실행. `claude -p`와 외부 키 입력은 저장소 규칙([ADR-0026](../../decisions/ADR-0026-official-cli-extension-points.md), [ADR-0028](../../decisions/ADR-0028-orchestrator-boundary.md))과 `.claude/settings.json`의 거부 대상
- Discord 화면은 미확인. 봇이 읽을 수 있는 채널 목록에 사용량 채널 부재
- `~/.claude`, `~/.codex`, `~/.gemini`, `~/.hive`의 직접 수정 없음. 실행 전후 `~/.codex/config.toml`, `~/.codex/AGENTS.md`, `~/.hive/config`의 파일 지문 동일

## 통과

| 항목 | 관찰 | 증명하지 못한 범위 |
| --- | --- | --- |
| OV170-204 | 수정이 든 28번에서 29번으로 갱신. 첫 실행에 종료 0, `프로그램 본체: 교체 검증 완료`, `hive --version`과 `npm ls -g`가 29번. 감시기와 다른 `hive` 프로세스 실행 중 | JSON 출력 형식. 실제 실행은 터미널 대화형. `.aigent-hive-*` 빈 껍데기 폴더 하나 잔존 |
| OV170-230 | 29번의 `monitoring_verified: true`, `healthy`. 40분 뒤에도 같은 프로세스, 관측 163회, 연속 실패 0 | PC 재시작 직후의 시작, 29번의 24시간 측정 |
| OV170-260 | `hive update`의 Codex 갱신 성공. 플러그인 파일 122개 일치, 전역 지침 갱신. 새 Codex 세션의 Skill 목록 30개에 `orchestrator` 포함. `overclock`은 설치돼 있고, 직접 부를 때만 쓰도록 설정된 4개 중 하나라 모델 목록에서 제외 | Codex 데스크톱 앱 화면 |

## 일부 확인

| 항목 | 확인 | 남은 확인 |
| --- | --- | --- |
| OV170-255·302 | 실제 설정의 이름 이전, 기준 20%와 Discord 채널 유지, 측정 지속. 옛 명령 2개와 옛 옵션 1개는 실행 없이 새 이름 안내 | 선행 항목의 완료 |
| OV170-248 | `hive doctor`에 세 호스트의 현재 버전과 필요한 버전 표시 | 버전이 낮은 실제 호스트에서의 세션 시작 안내 |
| OV170-257 | `hive usage check --host codex`의 추천 문장에 남은 양(5시간 100%), 큰 작업 권유, 초기화까지 남은 시간, 직접 시킨 일의 계속 진행 포함 | 세션 시작 화면, Discord 전송 |
| OV170-254 | 측정값이 없는 Claude 세션의 `hive usage check`가 경고만 하고 종료 0 | 실제 Codex·Antigravity 세션의 낮은 잔량, 알림 전송 |
| OV170-014 | Codex CLI 새 세션의 목록 30개와 직접 호출용 4개, 합계 34개 | Codex·Claude 데스크톱 앱, Antigravity 화면 |
| OV170-031·032 | `.hive/`가 없는 폴더의 Codex 세션 2회에서 안내 0건, 파일 변경 0건 | Codex의 Hive 훅은 미신뢰 상태라 실행 근거 아님. 사용자의 훅 승인 뒤 재확인. Claude 새 세션 |
| OV170-103 | 갱신 행렬 옛 정식판 12작업 중 11작업 통과. 승인 생략과 설정 없음의 링크 통과(Windows, JSON·글 모두). Codex에 도움말 프롬프트를 넣은 1회: 한국어 답변, 변경 0건, 백업 확인 전 중단 | 충돌의 링크(아래 결함 2). Codex 확인은 읽기 전용 폴더의 가짜 사용자 폴더 탓에 설정 언어·설치 방식 판정 불가. Claude 세션 |

## 실패와 결함

### 1. 갱신이 Discord 안내 문서를 바꾸지 않음(OV170-256)

- 증상: `~/.hive/guides/discord-usage-notifications.html`이 0.16.1에 든 파일과 바이트까지 동일. 웹훅 만들기와 `the usage guard stops a workflow` 안내 잔존
- 원인(코드 확인): `crates/hive-cli/src/user_install.rs`의 `seed_root_knowledge`가 이 안내를 사용자 지식과 같은 방식으로 처리. 파일이 있으면 기존 바이트 유지. 새 설치만 새 문서 사용
- 판단: 제품 결함. 세 호스트 공통 코드, 관찰은 Windows만
- 같은 검색의 다른 결과: 설치된 전역 지침 세 개와 Skill에는 없앤 기능 설명 0건. 이전 안내서의 옛 이름은 의도된 대응표

### 2. 고친 Hive Skill 파일이 있으면 갱신이 중간에 멈춤(OV170-103)

공개 꾸러미, 격리된 Windows 폴더, Antigravity 대역 하나. 설치된 `skills/ship/SKILL.md`에 한 줄 추가한 뒤 28번 → 29번

| 실행 | 결과 | 안내 |
| --- | --- | --- |
| 1차 | 종료 5, `hive.update-failed`. 프로그램은 29번, 설정은 미완료 | 원인 파일 이름은 JSON에 표시. 링크는 `#conflict` 대신 `#verification` |
| 2차 | 종료 2 | 원인 파일 이름 없음. 링크는 `#check-version` |
| 파일을 되돌린 뒤 | 종료 0, 갱신 완료 | - |

- 사용자가 고친 내용은 1차와 2차 모두 보존
- 0.16.1에서 시작하면 옛 프로그램이 설치 전에 거부(종료 2, 파일 이름 표시, 링크 없음)
- 판단: 제품 결함. 여러 호스트, Claude·Codex 파일, macOS·Linux는 미확인

### 3. 판정 보류: Claude 측정 안내

- 실제 Claude 데스크톱 세션의 `hive usage check --host claude`: 측정 없음, 해결 명령으로 `claude update` 표시. Claude Code는 이미 필요한 2.1.287보다 새 버전인 2.1.355
- 훅을 켜기 전에 연 세션이라 새 세션에서 재확인 필요
- 29번 설치 뒤 약 45분 동안 감시기의 Claude 값 갱신 없음(OV170-251)

## 유지관리자 안내 필요

| 할 일 | 항목 |
| --- | --- |
| 터미널에서 새 Claude Code 세션 열기 | OV170-031, 032, 246, 248, 251, 257, 263, 298 |
| Claude 데스크톱 앱 화면 | OV170-014, 103, 203, 247, 263, 267, 293 |
| 사용량 기준 근처의 새 Claude 세션 5회 | OV170-258 |
| 이 PC 새 Claude 세션의 Whale 미리 보기 | OV170-022 |
| Codex에서 Hive 훅 승인 | OV170-031 |
| Discord 화면 보기 | OV170-053, 169(설정 변경 승인 포함), 251, 254, 257 |
| Antigravity 대화 | OV170-160, 186, 254, 298 |
| 별도 승인 | OV170-180(Codex 턴 1회) |
| 실제 5시간 초기화 | OV170-167 |
