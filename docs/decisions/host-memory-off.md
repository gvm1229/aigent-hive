# 호스트 자체 메모리 끄기 권장

- 결정일: 2026-12-04(유지관리자 결정, OV170-076 결정 17·27)
- 대상: 0.17.0 다음 번호 시험판
- 기본: 사용자 설정에서 "호스트 자체 메모리 끄기"를 권장 선택지로 첫째에 제시하고 이유를 함께 표시
- 구현 위치: `hive setup --scope user --section tools --claude-memory-off status|preview|apply|decline|revert`, 설정 결과의 `host_memory`, Claude Code 세션 시작의 한 번 알림
- 관련 계획: [OV170-076 S19](../research/overhaul/OV170-076.md)

## 이유(설정 화면과 같은 문장)

설정 화면은 아래 문장을 그대로 사용. 시험이 두 문장 묶음의 일치를 확인

- 기억하는 곳이 둘이면 같은 규칙이 양쪽에 따로 적히고, 한쪽만 고치면 서로 다른 말을 하게 되는 구조. Claude 메모리는 그 호스트·그 프로젝트에만, Hive 지식은 선택한 모든 호스트에 적용
- 실제 사례(2026-12-04): 승인 규칙 하나가 Claude 메모리 파일 3개와 Hive 지식에 흩어져 에이전트가 필요 없는 승인을 질문
- 끄면 기억이 한곳에 모여 Hive의 점검과 기록 관문이 전부를 확인하고, 호스트를 바꿔도 같은 기억 사용
- 끄면 Claude의 자기 메모 새 기록·불러오기 중단. 기존 파일은 그대로 남지만 더는 읽히지 않는 상태
- 그대로 두면 양쪽에 계속 쌓이고, Hive는 기본으로 Claude 메모리를 점검하지 못함

## 적용 방식

- 끄기 선택: Hive가 `~/.claude/settings.json`의 `autoMemoryEnabled`를 `false`로 바꿈. 다른 설정 바이트는 그대로. 미리 보기 지문 승인 뒤에만 적용하고, 적용 전 `hive-backups`에 검증된 사본, 호스트 설정 기록(`.hive/state/host-settings.json`)에 되돌릴 편집 보관
- 그대로 두기 선택: 설정 파일 변경 없음. 답만 `.hive/state/host-memory.json`에 저장해 재질문 없음
- 되돌리기: `revert`가 Hive의 편집 하나만 정확히 되돌림. 그 뒤 사용자가 바꾼 값은 그대로 두고 손 수정 안내
- 기존 설치: 답이 없고 메모리가 켜져 있으면 Claude Code 새 세션 시작 때 한 번만 안내(보였다는 표시 `asked`를 답 파일에 기록, 훅의 유일한 쓰기). 에이전트는 첫 요청을 먼저 처리하고 그 턴 끝에 질문. 그 뒤에는 설정 실행이나 `status`로만 다시 확인. 답 없이 변경 금지
- 끄기 전 안내: 미리 보기가 "남길 메모는 먼저 Hive 지식에 기록"과 위치(`.claude/projects/<프로젝트>/memory/`), 메모리 파일 수(이름만 셈, 본문 미열람)를 보여 줌. 끄면 Claude가 그 파일을 더는 읽지 않기 때문
- 기존 메모리 파일: Hive의 읽기·삭제 없음. 옮길 항목 고르기는 S15(호스트 메모리 옵션)와 S18(기록 관문) 뒤의 후속 범위
- `hive uninstall`: Hive가 바꾼 값만 되돌림

## 호스트별 상태(2026-12-04 공식 문서 기준)

| 호스트 | 끄는 방법 | Hive 처리 |
| --- | --- | --- |
| Claude Code | `autoMemoryEnabled: false`(사용자 설정 파일), 또는 환경 변수 `CLAUDE_CODE_DISABLE_AUTO_MEMORY=1`. 끄면 메모리 파일의 새 생성·불러오기 중단 | 자동 변경 지원 |
| Codex | `~/.codex/config.toml`의 `[memories]`에 `use_memories = false`, `generate_memories = false`, 또는 앱 설정의 Codex 메모리 토글 | 손 안내만. 자동 변경 미지원 |
| Antigravity | 공식 문서에서 메모리 끄기 설정을 찾지 못함 | 미지원 |

## 증거 한계

- 출처: Claude Code 문서의 memory·env-vars·settings 쪽과 Codex 문서의 memories·config-reference 쪽(2026-12-04, 문서 조회 하위 에이전트의 확인)
- Claude Code에서 설정 변경이 적용되는 시점은 문서에 따로 적혀 있지 않아 새 세션 시작을 안내
- 끈 뒤 기존 메모리 파일이 디스크에 남는다는 점은 문서의 "새로 만들거나 불러오지 않음"에서 읽은 해석. 삭제 여부를 직접 적은 문장은 없음
- 관찰 1건(2026-12-04, Windows 11, Claude 데스크톱 앱 Code 탭): 유지관리자가 메모리를 끈 뒤 진행 중 세션에 "Instructions no longer present: …memory\MEMORY.md" 호스트 알림. 이 호스트에서 끈 뒤 기존 메모리 색인을 더는 읽지 않는 동작 확인. CLI는 미관찰
- `status`·미리 보기의 끄기 상태 판정은 사용자 설정 파일만 확인. 프로젝트·로컬·관리 설정이나 환경 변수가 덮어쓰면 표시와 실제가 다를 가능성
- Codex 자동 변경과 Antigravity 지원은 실제 실행으로 미확인
