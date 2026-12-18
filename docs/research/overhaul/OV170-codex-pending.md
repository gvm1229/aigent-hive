# Codex가 필요한 남은 확인 (Codex 재개 때 바로 실행)

- 기준일: 2026-12-01. 유지관리자 결정: Codex를 쓸 수 있을 때까지 실제 Codex가 필요한 시험만 미루고, 나머지 작업은 그대로 진행
- 재개 조건: 유지관리자가 Codex 사용을 다시 허락함(주간 사용량 초기화 예정 2026-12-15 00:39), 그리고 이 PC에서 `codex plugin list --json`의 2분 안 응답
- 관련 수정: [OV170-063](OV170-test6-fixes.md)(대답 없는 호스트는 건너뛰고 나머지 갱신 완료)

## 0. 사전 확인

1. `codex --version`과 `codex plugin list --json` 실행. 2026-12-01 이 PC(Windows 11 Pro, `codex-cli 0.171.0`)에서는 `plugin list`가 출력 없이 2분 넘게 멈춤. `codex --help`·`plugin --help`는 즉시 종료
2. 멈춤이 계속되면 로그인 창·네트워크 대기 여부를 사용자에게 확인 요청. 자격 증명 파일 열기 금지
3. 응답하면 `hive update --user-root ~` 재실행. 기대: 종료 0, 결과에 `unverified_hosts` 없음, Codex Hive 플러그인 확인 통과

## 1. 항목별 Codex 단계

| 항목 | Codex 단계 | 통과 기준 | 근거 |
| --- | --- | --- | --- |
| OV170-014 | Codex CLI 새 세션과 Codex 앱 새 대화에서 Hive Skill 목록 보기 | 33개 이름(`autonomous-workflow`·`ai-slop-cleaner`·`design-curate`·`aphrodite` 포함), `verified-workflow`·`code-polish` 미표시 | [OV170-014](OV170-014.md) |
| OV170-022 | Codex 세션에서 localhost 미리 보기 요청 | 지침대로 Whale 사용, 세션이 이미 연 탭 다시 쓰기(탭 없을 때만 새 탭) | [OV170-022](OV170-022.md) |
| OV170-031 | Codex 실제 세션에서 프로젝트 동기화 훅 확인(`hive project sync --hook codex`) | 훅 등록 위치 확인, 세션 시작 때 한 줄 안내 출력 | [OV170-031](OV170-031.md) |
| OV170-035 | 4단계(Codex 쪽 지식 기록·조회) | Claude 단계와 같은 결과 | [OV170-035](OV170-035.md) |
| OV170-042 | 실제 Codex가 확인증을 쓰는 흐름 | 확인증 기록과 검증 통과 | [OV170-042](OV170-042.md) |
| OV170-053 | Codex 긴 작업으로 사용량 보호 발동 | 보호 발동, 알림 창 없이 Discord 알림 | [OV170-053](OV170-053.md) |
| OV170-008 | 자율 시나리오의 Codex 작업자(OV170-005 뒤) | 시나리오 수용 기준 통과 | [계획](../../plans/active/0.17.0-autonomous-loop.md) |
| OV170-009 | 사용량 감시의 Codex 데스크톱 제어 연결(`codex-ipc` 파이프) 재조사 | 감시 확인이 경고 없이 통과하거나 새 제어 통로 결정 | [OV170-009](OV170-009.md), [test.4 기록](OV170-local-test4.md) |

## 2. 기록

- 결과는 각 항목 문서에 날짜 절로 추가하고 `python scripts/check-plan-state.py --write` 실행
- 모든 Codex 단계가 끝나면 이 문서의 표에 완료 날짜 표시
