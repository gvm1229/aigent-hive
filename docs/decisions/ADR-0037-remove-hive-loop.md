# ADR-0037: `hive loop` 삭제와 앱의 목표 모드 사용

- 상태: accepted
- 날짜: 2026-12-28
- 범위: 0.17.0 OV170-432
- 근거: 유지관리자 결정(2026-12-28), [계획](../plans/active/0.17.0-trusted-workflow.md), [구현 기록](../research/overhaul/OV170-432.md)
- 관련: [ADR-0019](ADR-0019-hive-native-iterative-execution.md), [ADR-0026](ADR-0026-official-cli-extension-points.md), [ADR-0029](ADR-0029-disk-floor.md), [ADR-0030](ADR-0030-overclock-mode.md), [믿고 맡기기 문서](../architecture/trusted-workflow.md)

## 배경

- `hive loop`는 끝날 때까지 일을 되풀이하는 상태 기록 명령 14개. 실제 반복은 언제나 앱이 실행
- 그 사이 앱에 목표 모드(`/goal`, Codex의 `create_goal`)가 생김. 같은 일을 하는 부품이 둘이면 사용자가 배울 것과 고칠 것도 두 배
- 유지관리자 결정: 앱의 기본 기능 우선, Hive는 빈틈만 담당. 명령 14개 모두 삭제

## 결정

1. `hive loop`와 그 아래 모든 입력은 한 줄 안내와 종료 2. JSON 코드는 `hive.loop-removed`. 옛 루프 기록 읽기 0건, 파일 쓰기 0건
2. 대신 쓸 것: 앱의 `/goal`이나 `autonomous-workflow` Skill
3. 사용자의 옛 기록(`.hive/loops`, `.hive/runs/*/graph`)은 읽기, 이동, 삭제 0건. 저장소 목록의 보존 규칙 유지
4. 저장된 옛 설정(`no_reply_mode`, `decision_wait_seconds`, `category_channels.loop`, roster의 `autonomous_loop`)은 오류 없이 읽고 값 유지. 새 설정에서 루프 채널 질문은 삭제
5. Discord 질문에 쓰는 부품(토큰과 ID 검사, 반응 이모지, 질문 기록, 답 판정)은 `discord_decision`으로 이동. OV170-417에서 다시 사용
6. `hive run checkpoint`, `hive run resume`, 사용량 허가의 종류 이름 `loop-iteration`은 유지

## 앞 결정에서 바뀌는 부분

| 결정 | 바뀌는 부분 | 그대로인 부분 |
| --- | --- | --- |
| ADR-0019 | Hive가 반복의 판단과 상태 기록을 소유한다는 결정 폐기. 반복은 앱 담당 | 모델 호출은 앱 소유, 제공자 API 금지, `Stop` 훅 반복 금지, 독립 검토의 서명 확인 |
| ADR-0026 | 반복의 연결 대상이 `hive loop` 기록에서 앱의 목표 모드로 변경 | 공식 확장점만 사용, 키 입력 주입과 `claude -p` 금지 |
| ADR-0029 | 디스크 검사 대상에서 `hive loop`의 새 반복 제외 | 10% 기준, 작업자 자리와 이어 하는 실행의 검사 |
| ADR-0030 | `--task`에 루프 ID 사용 불가. 자리 기록에 없는 작업은 `hive.overclock-task-unknown` | 끝나는 조건, 임대, 사용자의 요청으로만 시작 |

## 제외한 방법

- 명령만 숨기고 코드 유지: 쓰지 않는 코드의 시험과 보안 검토가 계속 필요
- 옛 기록 자동 삭제나 변환: 사용자 자료를 허락 없이 바꾸는 일
- `hive loop`를 앱의 목표 모드로 자동 연결: Claude는 사용자가 직접 보내야만 목표 모드 시작([시험](../research/overhaul/OV170-431.md))

## 한계

- 진행 중이던 옛 루프를 이어받는 기능 없음. 남은 기록은 사람이 읽을 수 있는 파일
- Discord 결정 질문을 보내는 명령은 OV170-417까지 없음. 답변자 등록과 채널 설정은 그대로 동작

## 되돌리기

- 병합 커밋 하나를 되돌리면 복구. 사용자 자료를 바꾸지 않아 자료 복구 작업 없음
