# OV170 test.29 실제 Antigravity 대화

- 기준일: 2026-12-25, Windows 11, Antigravity 앱 2.43.1, Google AI Pro, Hive 플러그인 `0.17.0-test.29`
- 유지관리자가 직접 연 대화 1개. 폴더는 일회용 Hive 프로젝트 `slots`. 대화의 결과는 안내 세션이 전달했으며 작업자의 직접 확인 없음
- 증명 범위: Antigravity 앱. Google은 Antigravity IDE를 다른 제품으로 구분하므로 IDE에는 미적용

## 약관(OV170-160의 필수 조건 1)

작업자가 같은 날 공개 [약관](https://antigravity.google/terms/)과 [FAQ](https://antigravity.google/docs/faq/)의 원문을 따로 확인. 법률 자문이 아닌 원문 요약

| 구분 | 내용 |
| --- | --- |
| 금지 | 서비스의 권한이나 인증 정보를 공식 실행 환경 밖의 제3자 도구에서 직접 사용 |
| 금지 | 실행 환경의 수정이나 우회, 외부 에이전트 루프를 위한 모델 중계로의 전용 |
| 금지 | 여러 사용자의 권한 공유나 재판매 |
| 허용 | 수정하지 않은 Antigravity를 지원되는 인터페이스로 실행. 다른 도구의 하위 에이전트로 호출, CLI headless, 사용자 정의 에이전트·Skill·훅·플러그인 포함 |

- 판정: 사람이 연 대화 안에서 내장 하위 에이전트를 쓰는 방식은 허용 범위
- OV170-028의 거부 이유 "약관 위험"은 지금 원문과 불일치. 자동 실행 금지는 약관과 별개인 유지관리자 결정(2026-12-17)이라 그대로 유지. 근거 문구의 수정은 OV170-326

## 결과

| 항목 | 판정 | 근거 | 남은 확인 |
| --- | --- | --- | --- |
| OV170-160 | 필수 조건 둘 충족 | 위 약관, 사람이 연 대화 | 선택 능력의 실제 실행. 에이전트가 보고한 도구는 `invoke_subagent`, `manage_subagents`, `send_message`, `define_subagent`, `swarm`, `run_workflow`. 모델 지정과 격리 작업 공간도 실행 전 |
| OV170-298 | Antigravity 통과 | 측정값이 없어도 `hive usage check` 종료 0, `hive.usage-observation-warning`, 작업 계속 | 실제 Codex, 제안 끄기 |
| OV170-186 | 앱은 Hive에서 측정 불가로 관찰 | 대화 전후 모두 `usage-unknown`(기록 없음) | IDE 확인, `agy usage --json`의 대화 전후 비교 |
| OV170-014 | Antigravity 앱 통과 | Skill 34개. `usage-monitor`, `wrap-up`, `overclock` 있음 | Codex 데스크톱 앱 |

- `agy usage --json`은 같은 PC에서 값 제공: Gemini 5시간 99%, 주간 99%, Claude·GPT 묶음 100%. 안내 세션이 14:07에 1회 실행(대화 0회, 토큰 0). 계획은 사람이 직접 실행하는 도구로 정했으므로 실행 주체를 함께 기록
- 결함 후보: 측정 불가 안내의 해결 방법이 터미널 CLI의 상태 표시줄 연결. 앱 사용자에게 맞지 않는 안내일 가능성
