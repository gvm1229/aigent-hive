# OV170-262 보완: 매 차례 진행률 보고

- 쉬운 요약: 지휘 세션이 병합이 있을 때만이 아닌 매 차례 끝에 진행률을 "63% (24/38)"처럼 보고
- 진입: 유지관리자 2026-12-24. "Edit the orchestration skill so that it reports on progress in percentage every turn, not just when a merge is detected."
- 앞선 기록: [OV170-262](OV170-262.md). 그 기록의 보고 조건(병합 확인과 작업 종료)을 이 보완으로 교체

## 변경

- Skill 2절의 문장: 병합이 없는 차례와 알림으로 깨어난 차례를 포함해 매 차례 끝에 퍼센트, 개수, 가장 큰 남은 항목 보고. 본문 120줄 유지, 사본 5곳 동일
- `development-workflow.md`: 지휘 세션은 매 차례, 작업자 세션은 작업 완료 때 보고
- `docs/skills.md`, 출시 노트 SCOPE-71·SCOPE-80, 구독자용 노트, 계약 시험

## 확인

- Windows 11 로컬 결과는 PR 본문에 기록
- 강제 수단 없음. Skill 지시이므로 보장 없음
- 미확인: 실제 지휘 세션의 매 차례 보고. 다음 시험판 설치 뒤 확인
