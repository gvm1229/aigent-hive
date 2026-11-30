# 0.17.0-test.4 이 PC 확인 (2026-11-30)

- 실행: Windows 11 Pro 10.0.26300, Claude Code 데스크톱 앱 세션(Opus 5.5). 기준 `develop` `7c91d47b`(PR #133 병합 포함)
- 호스트 버전: Claude Code 2.1.332, Codex CLI 0.171.0, Antigravity CLI 1.2.17, Whale 5.41.429.7
- 인계 목록: [OV170-local-handoff](OV170-local-handoff.md)

## 준비

| 단계 | 결과 |
| --- | --- |
| 사용량 사전 확인 | `hive usage enforce` → `hive.usage-observation-warning`(상태 표시줄 측정 없음, 경고 뒤 계속) |
| 백업 | `~/hive-backups/2026-11-30-pre-0.17.0-test.4/`: `~/.hive/{config,install,knowledge,state}`와 `~/.claude/{CLAUDE.md,settings.json}`·`~/.codex/AGENTS.md`·`~/.gemini/GEMINI.md`. 파일 812개, 목록 `2026-11-30-pre-0.17.0-test.4.sha256`(지문 `sha256:cc2a8486…6b9e`), `sha256sum -c` 통과 |
| 설치 | `npm install -g aigent-hive@0.17.0-test.4` → `AIgent Hive v0.17.0-test #4`. npm `latest=0.16.1`, `test=0.17.0-test.4` 유지 |
| `hive update --non-interactive --confirm` | **실패, 종료 5** `hive.update-failed`. `--channel test`로 다시 해도 동일. 진단: `monitor update incomplete: new controller and four fresh observations were not verified`. 설치 기록·호스트 투영은 18:22–18:23에 test.4로 변경(`steps.harness=unverified`, `settings=incomplete`) |
| `hive install --scope user --hosts codex,claude,antigravity --validate` | 통과 `hive.user-install-multi-host-valid`(codex 0.171.0, claude 2.1.332, antigravity 1.2.17). PowerShell에서는 `'codex,claude,antigravity'`처럼 따옴표 필요(없으면 배열로 나뉘어 `hive.user-install-invalid-input`) |

### 갱신 실패 원인

- `usage_monitor.rs`의 `monitoring_verified`는 Codex 데스크톱 제어 연결(`control_compatibility == "compatible"`, `control_connected`)을 요구
- 이 PC 상태: 감시 실행 중·하트비트 정상·관측 5회 정상(`sensor_health=healthy`)이지만 `desktop_compatibility.error = desktop-control-unavailable`. Codex 주간 남은 사용량 0%(초기화 2026-12-15 00:39), 사건 `sensor-unresponsive` 기록
- `upgrade.rs`의 확인 반복은 `sensor_health == "idle"`일 때만 제어 연결 없이 통과. 관측은 정상인데 제어만 안 되는 상태는 70초 뒤 항상 실패
- 근본 원인(기존 조사): 이 PC의 Codex 앱(`OpenAI.Codex` 26.1120.6357.0)에 `codex-ipc` 파이프가 없음([OV170-009 2026-11-29 조사](OV170-009.md#사용량-감시-확인-실패-원인2026-11-29-조사)). 새 사실: 그 상태가 이제 `hive update` 전체 종료 5의 원인
- 판단: 제품 결함 후보. 앱 제어가 안 되는 PC에서 사용자의 `hive update`가 매번 실패로 끝남(설치는 바뀌었는데 실패 보고). 수정 방향(제어 불가를 경고로 낮출지)은 유지관리자 질문
- 증명 범위: 이 PC의 실패 재현 2회와 상태 JSON. 미증명: Codex 앱 제어가 연결되는 PC에서의 통과

## 항목별 결과 요약

| 항목 | 판정 | 근거 |
| --- | --- | --- |
| OV170-031 | Claude 통과, Codex 실제 세션 미실행 | [OV170-031](OV170-031.md#이-pc-test4-2026-11-30) |
| OV170-032 | 훅 수준 통과, 실제 세션 미실행 | [OV170-032](OV170-032.md#이-pc-test4-2026-11-30) |
| OV170-036 이동 | 통과 | OV170-031 절 |
| OV170-051 | 훅 수준 전부 통과, 실제 세션은 규칙 2 한 건만 | [OV170-051](OV170-051.md) |
| OV170-035 | 미실행(실제 세션 필요) | [OV170-035](OV170-035.md#이-pc-test4-2026-11-30) |
| OV170-026 | 채택 불필요 판정, 등록 목록 미리 보기 4개 누락 | [OV170-026](OV170-026.md#이-pc-test4-2026-11-30) |
| OV170-052 | JSON 통과, 사람용 안내 줄 누락(실패), 에이전트 단계 미실행 | [OV170-052](OV170-052.md#이-pc-test4-2026-11-30) |
| OV170-014 | 파일 수준 세 호스트·Claude Code 통과, 나머지 앱 미확인 | [OV170-014](OV170-014.md#이-pc-test4-2026-11-30) |
| OV170-022 | Whale의 Claude in Chrome 연결·localhost 미리 보기 통과 | [OV170-022](OV170-022.md#이-pc-test4-2026-11-30) |
| OV170-027 | 캡처·고정물·시험 | [OV170-027](OV170-027.md#이-pc-test4-2026-11-30) |
| OV170-005·053·008 | 사용자 단계 대기 | 아래 |

## 사용자 단계 대기

- OV170-005: 봇 생성·토큰 입력·채널/사용자 ID·반응 누르기는 사용자 몫. test.4에 기능 없음 → 개발 빌드(`scripts/dev-install.sh --sandbox`) 또는 다음 시험판
- OV170-053: 로그아웃·로그인, 웹후크 환경 변수, Codex 긴 작업(주간 0%라 2026-12-15 전 불가). 현재 예약 작업 실행기는 `powershell.exe`(test.4는 #133 반영 전, 예상 결과)
- OV170-008: 005 뒤. Codex 작업자는 주간 사용량 0%라 2026-12-15 전 불가

## 유지관리자 결정(2026-11-30, 선택형 질문)

| 질문 | 답 | 후속 |
| --- | --- | --- |
| 앱 제어 불가 시 `hive update` 종료 5 | 경고로 낮춤 | PR #135 |
| 감시 신뢰성(경고만 반복되는 상태 회피) | 멈추기 복구가 먼저 | 갱신은 경고 1회, `usage monitor enable`은 엄격 유지, Codex 재개(2026-12-15 이후) 때 새 제어 통로 조사 |
| Antigravity 1.2.17 묶음 | 모르는 묶음 무시 | PR #136 |
| 0.16.1 출력 안내 줄 | 0.16.1이 보여 주는 칸으로 | PR #139 |
| 등록 목록의 작업 사본 | 항상 제외하도록 고침 | PR #137 |
| 소스 저장소 작업 폴더 질문 | `hive-source.json` 예외 | PR #137 |
| Claude 브라우저 강제 겹 | 적용 | 적용 완료(OV170-022) |
| OV170-035 시험 사실 3개 | 삭제 | `~/hive-backups/2026-11-30-ov170-035-test-facts/`에 사본 뒤 삭제, 색인 갱신. 사용자 전역 사실을 지우는 CLI 명령 없음(제품 공백) |
| 미등록 프로젝트의 지식 기록 | 처음 기록 때 자동 등록 | 구현 중 |
| 질문 형식 | 선택형 질문 | PR #138 |
