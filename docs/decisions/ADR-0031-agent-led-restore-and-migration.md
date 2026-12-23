# ADR-0031: 백업 복원과 읽을 수 있는 옛 자료 이전은 AI 에이전트에 맡김

- 상태: accepted
- 날짜: 2026-12-21
- 범위: 0.17.0 OV170-209(감사 결함 5 나머지), OV170-224(업그레이드 계약 U3 문구)
- 근거: 유지관리자 답(2026-12-21, cloud coordinator 세션, 질문 Q4·Q5 [#395](https://github.com/gvm1229/aigent-hive/issues/395))
- 관련: [업그레이드 계약](../architecture/upgrade-contract.md) U3·U6, [OV170-103](../research/overhaul/OV170-103.md)의 도움 페이지 AI 프롬프트

## 배경

- Q4: 이전 갱신의 거래 기록에 쓸 수 있는 백업이 있는데 그 뒤 호스트 상태가 바뀌어 엄격한 되돌리기가 실패하면, 그 호스트의 이후 모든 갱신이 같은 곳에서 멈춤
- Q5: 0.17.0 첫 실행 뒤에도 읽을 수 있는 옛 버전 사용자 자료(프로젝트 답·사용자 설정 v1, roster v0)는 바이트 그대로. 계약 U3 문구 "옛 버전 파일은 백업 뒤 이전"과 차이

## 유지관리자 답(원문)

Q4:

> 1. There are too much variables to make that operation purely cli-based. If a backup is to be restored purely via CLI, the CLI must show a warning to the user that there may be some loss when restoring backup due to overwrites. But there must not be any warning regarding that the action is irreversible because the user's original files must be backed up beforehand so that the user can always return the way they were any time.
> 2. Instead, the recommended way of restoring a backup is to leave it to the AI agent. The AI agent can judge themselves and cherry-pick the changes to make the final result. That's the way to do it reliably.

Q5:

> same as Q4. Just too much variables. Leave it to the AI agent. The user should be provided with the prompt to input to the AI agent.

## 결정

- 백업과 현재 상태를 합치는 판단의 CLI 자동 처리 금지. 권장 경로는 AI 에이전트가 두 상태를 비교해 필요한 변경만 골라 최종 결과를 만드는 것
- Hive는 그 경로를 위해 사용자에게 AI 에이전트에 넣을 프롬프트를 제공. 프롬프트 내용: 백업 위치, 현재 파일 위치, 바뀐 항목, 지킬 규칙(사용자 변경 보존, 덮어쓰기 전 현재 상태 백업). 프롬프트 언어 규칙은 OV170-103 도움 페이지 기준(영어 한 벌, 응답 언어는 Hive 설정 `interface_language`)
- CLI만으로 복원(`hive storage backup restore`)할 때는 덮어쓰기로 일부 변경이 사라질 가능성 경고와 AI 에이전트 경로 안내를 표시. "irreversible"·"되돌릴 수 없는 작업"류 경고 금지. 이유: 복원이 덮어쓰기 전에 지금 상태를 먼저 백업하므로 언제든 원래 상태로 복귀 가능. 이 사전 백업은 필수
- Q4 적용: 엄격한 되돌리기가 실패한 거래 기록과 그 백업은 지우지 않고 보관 폴더로 옮겨 갱신의 막다른 길을 없앰. 백업 내용의 자동 재적용 없음. 그 호스트의 결과에 보관 위치와 AI 에이전트 프롬프트 표시, 실패 보고는 그 호스트만
- Q5 적용: 읽을 수 있는 옛 버전 사용자 자료는 첫 실행에서 다시 쓰지 않고 그대로 둠(PR #513 동작 유지). 계약 U3 문구를 "읽을 수 없는 형식만 백업 뒤 이전, 읽을 수 있는 옛 버전은 그대로"로. 옛 형식이 남아 있으면 첫 실행 보고에 그 파일 목록과 현재 형식으로 바꾸고 싶을 때 AI 에이전트에 넣을 프롬프트 표시

## coordinator 해석(답에 명시되지 않은 부분)

- Q4의 "막다른 길 제거"(계약 U6)는 유지. 보관 뒤 다음 갱신은 평소처럼 Hive 소유 항목의 원하는 상태를 다시 맞추고, 그 전에 지금 상태를 백업. 사용자 변경과 백업의 합치기만 AI 에이전트 몫
- `hive setup` 재실행 때의 기존 v1 → v2 변환은 그대로 유지(기능 제거 아님)

## 결과

- 구현 작업: Q4는 OV170-209 작업 이슈, Q5는 OV170-224 작업 이슈
