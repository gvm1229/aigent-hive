# OV170-263 세션 이름의 `[orchestrator]` 표시: 설계

- 쉬운 요약: orchestrator Skill을 부른 세션의 이름 앞에 `[orchestrator]`를 붙여 목록에서 바로 구분
- 진입: 유지관리자 2026-12-24. Claude Code에 구현, 다른 앱은 지원하지 않는 이유 기록. 데스크톱 앱도 명시 대상
- 상태: 구현 전. 계획 항목은 [활성 계획](../../plans/active/0.17.0-orchestrator-skill.md)

## 내용

- 대상: Claude Code CLI와 Claude 데스크톱 앱의 Code 탭, 둘 다 필수
- 변경(CLI): Hive Claude 플러그인의 `UserPromptSubmit` 훅이 사용자 메시지의 orchestrator 호출을 감지해 `hookSpecificOutput.sessionTitle`로 지금 제목 앞에 `[orchestrator] `를 붙임. 이미 붙어 있으면 변경 없음. 훅 입력에 `session_title`이 없는 경우 처리 필수(첫 메시지에서 부재 확인). 오류가 나면 빈 답으로 끝내 작업에 영향 없음
- 변경(데스크톱 앱, 유지관리자 결정 2026-12-24 "앱 이름 변경 도구"): Skill 본문에 한 줄 추가. 한 번만 붙이고 이미 붙어 있으면 그대로 둠. 앱의 이름 변경 도구(`mcp__ccd_session_mgmt__set_session_title`, `session_id: "self"`)가 있으면 지휘 세션이 자기 제목 앞에 `[orchestrator] `를 붙임. 훅과 달리 강제가 아닌 지시. Skill 본문이 120줄 제한에 닿아 있어 다른 줄 정리 필요
- 데스크톱 앱에서 훅만으로 부족한 근거(2026-12-24, Windows PC, 유지관리자 승인 아래 임시 훅 시험 뒤 원상 복구): 훅의 `sessionTitle`은 기록에 남았으나 앱이 자기 제목을 네 번 다시 써서 목록의 제목은 그대로. 앱 도구로 바꾼 제목은 유지 확인. 앱이 만든 제목은 묻지 않고 교체, 사용자가 직접 정한 제목은 승인 질문 표시
- 범위 밖: `orchestrator-cloud` 호출, 에이전트가 스스로 Skill을 부른 CLI 세션(훅의 감지 대상 밖)
- Codex·Antigravity 미지원과 이유(2026-12-24 공식 문서 확인): 두 앱의 훅 출력에 세션 이름 항목 부재. Codex는 사용자의 `/rename`과 호출 주체가 문서에 없는 app-server `thread/name/set`, Antigravity는 사용자의 `/rename`뿐. 이 이유를 `docs/skills.md`의 orchestrator 설명과 구현 기록에 기록하고, Skill 본문에는 두 앱에서 이름이 바뀌지 않는다는 표시만 추가
- 시험: OT-1 호출 감지와 접두어 추가, OT-2 이미 붙은 제목 변경 없음, OT-3 다른 Skill·일반 메시지에서 출력 없음, OT-4 훅 오류와 `session_title` 부재 때 안전한 답, OT-5 Codex·Antigravity 훅 출력에 제목 항목 0개, OT-6 Skill 본문의 데스크톱 앱 이름 변경 지시를 계약 시험으로 확인
- 실제 확인: 시험판 설치 뒤 CLI 새 세션 1회, 데스크톱 앱에서 사용자가 직접 시작한 세션(자동 제목) 1회와 사용자가 제목을 정한 세션 1회. 직접 시작한 세션의 동작은 미검증
