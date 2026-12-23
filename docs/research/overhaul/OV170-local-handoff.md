# 0.17.0 local 인계 — local 세션 시작점

> 2026-12-14: 지난 기록. 현재 시작점은 [0.17.0 인계](OV170-handoff-2026-12-14.md)

- 갱신: 2026-11-29 cloud 세션. 기준 `develop`(cloud 범위 전부 병합 뒤). 이전판: 2026-11-28 PR [#114](https://github.com/gvm1229/aigent-hive/pull/114)
- 규칙: [실행 장소](../../plans/overhaul/venue.md#넘기기)와 [`autonomous-workflow`](../../../.agents/skills/autonomous-workflow/SKILL.md). 결과는 각 항목의 `<ID>.md`에 기록, 통과하면 `complete`, 실패하면 `agent-owned`로 되돌리고 근거 첨부
- 금지: `claude -p`, 공급자 API 호출, 자격 증명 파일 작성·검사, 에이전트의 전역 `~/.claude`·`~/.codex`·`~/.gemini` 직접 수정. 백업은 `~/hive-backups/`
- 승인 필요: 정식 출시·main 통합(별도 명시 승인)
- 2026-11-30 승인: OV170-005 봇 토큰 보관(반응 이모지 답), OV170-008 무인 자율 전체 실행, OV170-027 전역 Antigravity 설정 임시 연결, `0.17.0-test.4` 게시와 이 PC 설치

- 2026-12-01: `0.17.0-test.5` 실제 Mac 확인·병합·게시 순서는 [Mac 인계](OV170-mac-handoff.md)
- 2026-12-01: test.6 설치 확인과 대답 없는 호스트 수정은 [test.6 뒤 수정](OV170-test6-fixes.md), 실제 Codex가 필요한 남은 확인은 [Codex 남은 확인](OV170-codex-pending.md)

## 2026-11-29 cloud 완료 요약

- 병합: #116(OV170-037–044), #117(038 후속), #118(공용 권한 설정), #119(037·040 결정), #120(046–050), #121(013·024·026 cloud·033 판정), #122(로컬 lane 주의), #123(045 B1·Windows 잠금 경합), #124(045 S1–S3·N1), #125(036·033·026·049 결정), #126(OV170-052 이전 안내)
- 유지관리자 결정: 036 (가) Copier 답 파일만 유지하고 합치기, 033 (a) 추적 유지, 026 채택 불가 시 백업 재설치 유지, 049 세션 끝 1회 `Stop` 예외 승인
- OV170-045 Fable 재검토: REQUEST CHANGES 지적 전부 반영, 남은 nit은 [OV170-045](OV170-045.md) 후속 목록

## 0. 준비

```powershell
git switch develop
git pull --ff-only
hive --version
```

- 실제 앱 확인용 설치: `0.17.0-test.4`(게시 뒤). 게시 전에는 `scripts/dev-install.sh --sandbox`의 개발 빌드를 별도 시험 폴더·`--user-root`에서 사용([개발 안내](../../guides/development.md#local-developer-binary)). 실제 사용자 환경 변경은 시험판으로만
- 0.16.1에서 갱신하는 확인은 [0.17.0 이전 안내](../../../harness/release/0.17.0/migration-guide.md)를 에이전트가 그대로 따르는지 함께 기록

## 대기 항목

| 항목 | local 단계 | 기대 결과 |
| --- | --- | --- |
| OV170-051 | 이 PC(Windows)에서 사용자 폴더 세션·다른 폴더 첫 세션·`.hive/` 프로젝트 세션 확인 | 사용자 폴더는 묻지 않고 작업 폴더 사용, 다른 폴더는 한 번만 질문, 프로젝트는 질문 없음. 8.3 짧은 이름·junction 포함. macOS는 기기 접근 시점 |
| OV170-031·032 | [OV170-031 인계](OV170-031-local.md) 단계 1–6. 036 설정 이동 포함 | 한 줄 안내, `project.toml`·`project.lock` 생성과 옛 설정 파일 이동(`data.moved_settings`), 자동 커밋 0건, `.hive/` 없는 폴더 변경 0건 |
| OV170-035 | [OV170-035 인계](OV170-035-local.md) | 지식 자동 기록 뒤 최종 응답에 하위 기능 이름과 기록 목록 |
| OV170-026 | [OV170-026 인계](OV170-026-local.md) | 이 PC의 이전 설치 채택 또는 백업 재설치 대체, `hive project registry rebuild` 결과 |
| OV170-052 | [OV170-052 인계](OV170-052-local.md). 0.16.1 설치 PC에서 에이전트에게 0.17.0 갱신을 맡기고 완료 결과의 `data.migration_guide`, `hive migration guide`, 호스트 plugin 안 `docs/migrations/0.17.0.md` 사용 확인 | 에이전트가 안내 순서대로 진행, 승인 지점에서 멈추고 사용자에게 질문 |
| OV170-014 | 0.17.0 설치 뒤 Codex CLI·Claude Code·Antigravity·Codex 앱·Claude 앱의 Hive Skill 목록 | 33개 이름(`autonomous-workflow`·`ai-slop-cleaner`·`design-curate`·`aphrodite` 포함), `verified-workflow`·`code-polish` 미표시 |
| OV170-022 | Whale 기본 브라우저인 이 PC에서 `hive setup --scope user --section tools` 뒤 Claude·Codex localhost 미리 보기 | 지침에 Whale 표시, Claude in Chrome 확장 연결 기록(실패 시 Chrome 안내), 세션이 이미 연 탭 다시 쓰기(탭 없을 때만 새 탭) |
| OV170-005 | [OV170-005 인계](OV170-005-local.md). cloud의 반응 기반 수신 구현 병합 뒤 사용자가 봇을 만들고 토큰을 직접 입력, 두 루프 동시 결정 요청 | 각 루프가 자기 메시지의 반응만 수신, 채널 메시지 무시, 응답·미응답 경로, `autonomous_loop = "deny"` 제공자 호출 0건 |
| OV170-008 | OV170-005 뒤 `tests/work/` 빈 프로젝트에서 무인 자율 전체 실행(승인 완료) | 실제 반복 신호·확인증·취소 근거, 아침 보고서 |
| OV170-027 | [캡처 절차](OV170-027.md#캡처-절차승인-뒤)대로 Antigravity 1.2 실제 콜백 캡처(승인 완료) | 고정물 시험 통과, COMPAT-09 미검증 해제 |
| OV170-009·010 | `0.17.0-test.4` 게시와 세 OS 수용(승인 완료), OV170-008 뒤 마지막 번호 시험판 | `tests/results/` 근거, 이어서 OV170-010 |
| OV170-023 | 0.17.0 main 통합 뒤 Upstream sync 수동 실행 | "No upstream change." 또는 `chore/upstream-sync` PR |

## 결과 기록

- 항목별 `<ID>.md`에 화면·명령 출력·판정 기록, 계획 상태 갱신 뒤 `python scripts/check-plan-state.py --write`
- 사용자 승인이 필요한 항목은 질문을 한 번에 모아 끝에서 확인
