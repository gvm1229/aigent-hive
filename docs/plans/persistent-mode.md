# Hive 지속 모드 계획

> 작성일: 2026-12-23
> 목표 버전: 0.17.0 정식판 뒤, 정확한 번호 미지정(유지관리자 결정 2026-12-23)
> 상태: **종료**(2026-12-28). 구현 없음. [믿고 맡기기 계획](active/0.17.0-trusted-workflow.md)에 흡수
> 기준: `develop` 35ab75ebd, Codex CLI 0.179.0, Claude Code 2.1.355

## 처리 결과(2026-12-28)

| 단계 | 결과 |
| --- | --- |
| PST-001 호스트 동작 확인 | 목표 모드 부분은 [시험](../research/overhaul/OV170-431.md)으로 대체. `clock.sleep`은 미시험 |
| PST-002 Skill 지침 | OV170-434에 흡수 |
| PST-003 합격 뒤 개선 | 제외. 대상인 `hive loop` 삭제 |
| PST-004 휴식 기록 | 제외. 대상인 `hive loop` 삭제 |
| PST-005 호스트 안내 | OV170-434와 OV170-438에 흡수 |
| PST-006 실제 수용 | OV170-439에 흡수 |

아래는 당시 계획의 보존본. 실행 금지.

## 쉬운 요약

지속 모드는 "다 했다"고 말하기 전에 스스로 다음 할 일을 찾는 작업 방식. Codex Persistent mode와 비슷한 행동을 Claude와 Codex 양쪽에서 제공.

- 지침: `autonomous-workflow` Skill에 "끝내기 전 자문"과 "기다리는 법" 추가
- 안전장치: `hive loop`의 예산, 점수표, 사용량 하한 재사용
- 새 기능: 합격 뒤에도 개선을 이어 가는 선택 설정과 쉬는 이유·깨어날 시각 기록

## 원본에서 확인한 사실

| 사실 | 근거 | 확인 수준 |
| --- | --- | --- |
| 추론 수준 `persistent`와 전용 지시문의 결합 | 이 PC의 Codex 모델 목록 | 파일 확인 |
| 추론 수준 `persistent` 제공 모델은 `gpt-6.3-astra` 하나 | 같은 목록 | 파일 확인 |
| 24시간 마감 안내와 12시간마다 갱신, 강제 종료 아님 | 같은 목록, [PR 66740](https://github.com/openai/codex/pull/66740) | 파일·소스 확인 |
| 최대 12시간의 `clock.sleep`, 새 입력 때 조기 종료 | [sleep 소스](https://github.com/openai/codex/blob/main/codex-rs/core/src/tools/handlers/sleep.rs) | 소스 확인 |
| 쉬는 동안 모델 토큰 0, 일부 작업의 토큰 사용 증가 | [OpenAI 문서](https://learn.chatgpt.com/docs/long-running-work) | 문서 확인 |
| `codex exec`의 목표 완료까지 여러 턴 진행 | [PR 66928](https://github.com/openai/codex/pull/66928) | PR 설명 확인 |
| Claude `/goal`의 턴마다 별도 모델 판정 | [Claude 문서](https://code.claude.com/docs/en/goal) | 문서 확인 |
| Claude `/loop`의 1분–1시간 자율 간격, 열린 세션 필요 | [Claude 문서](https://code.claude.com/docs/en/scheduled-tasks) | 문서 확인 |

실제 Persistent mode 실행은 0회. 모델 훈련에서 나온 끈기는 재현 범위 밖.

## 결과와 제외

완료 기준:

1. 사용자의 명시 요청 때만 지속 모드 시작
2. 첫 합격 뒤에도 범위 안의 의미 있는 개선 지속, 정체·예산·사용량 하한에서 정지
3. 외부 일을 기다릴 때 반복 질의 없이 휴식, 기록한 다음 행동부터 재개
4. 승인 경계와 사용량 모니터 유지

제외:

- Stop 훅 중심 반복과 Hive의 모델 직접 실행([ADR-0019](../decisions/ADR-0019-hive-native-iterative-execution.md)에서 기각)
- `claude -p`, 외부 키 입력, 상주 프로그램
- Antigravity 작업자
- Astra 모델 자동 선택. 사용자의 명시 요청 때만 Codex 원본 Persistent mode 안내

## 설계 결정

- 새 Skill 대신 `autonomous-workflow` 확장. 이유: 묻지 않고 진행하는 규칙과 승인 경계의 중복 방지
- 시작 조건: "지속 모드", "persistent mode", "계속 개선"처럼 사용자가 말한 경우. 일반 자율 작업은 지금 동작 유지
- 짧은 작업은 Skill만 사용. `.hive/`가 있는 프로젝트의 긴 작업은 `hive loop` 함께 사용
- 사용자의 새 요청은 기존 작업에 추가. 방향 변경·중지·취소 표현만 기존 작업 교체
- 범위 확대 금지. 다음 할 일은 원래 목표의 결함, 미검증 부분, 점수표 항목 개선으로 한정
- 합격 뒤 개선은 새 정지 이유 없이 기존 `Plateau`와 예산 재사용

## 단계

### PST-001 호스트 동작 확인

- 선행: 시작 승인. 담당: Agent
- 범위: `tests/work/persistent-mode/`의 빈 프로젝트, 전역 설정 변경 없음, Astra와 GPT 6.2 제외
- 질문과 판정:

| 질문 | 방법 | 결과별 처리 |
| --- | --- | --- |
| `gpt-6.1-terra` medium에서 `clock.sleep` 사용 가능 여부 | 60초 휴식 요청 1회 | 불가: Codex 대기는 막히는 명령 하나로 대체 |
| `codex exec`에서 목표 생성과 여러 턴 진행 여부 | 작은 2단계 목표 1회, `--json` 턴 수 확인 | 불가: 지금의 반복별 `codex exec` 유지 |
| Claude Agent의 `/goal` 직접 시작 가능 여부 | 대화형 세션 1회 | 불가: 사용자가 입력할 `/goal` 한 줄 제시, 없어도 Skill만으로 진행 |

- 완료: 명령, 버전, 토큰, 결과를 `docs/research/`에 기록하고 PST-002·PST-005의 해당 문장 확정
- 중단: 사용량 모니터 정지 또는 질문당 2회 실패. 실패한 기능은 미지원 처리

### PST-002 Skill 지침

- 선행: PST-001
- 변경: `harness/skills/autonomous-workflow/SKILL.md`에 짧은 안내 1개, 새 `references/persistent-mode.md`에 본문
- 함께 맞출 사본: `harness/template/.agents/`, `harness/template/.claude/`, `harness/plugins/aigent-hive/`, `.agents/skills/`의 같은 Skill. 기존 동기화 스크립트 우선 사용
- 본문 규칙:
  1. 시작 때 목표, 제약, 확인 방법, 멈출 때를 한 번 확정
  2. 끝내기 전 "사용자가 '계속해'라고만 답하면 무엇을 할까" 자문. 의미 있는 범위 안의 일이면 바로 진행
  3. 첫 합격 결과를 출발점으로 보고 약점과 미검증 부분 점검
  4. 2회 연속 의미 있는 개선이 없으면 종료
  5. 할 일이 남으면 휴식 금지. 휴식 전 기다리는 일, 깨어날 조건, 다음 행동 한 줄 기록
  6. Claude는 백그라운드 감시 우선, 없으면 공식 `/loop`. Codex는 PST-001 결과 사용
  7. 중요한 중간 결과는 턴을 끝내지 않고 짧게 알림
- 확인: 사본 일치 검사, Skill 경로 시험에 명시 요청 1건과 일반 자율 요청 1건 추가. 일반 요청의 지속 모드 진입 0건
- 한계: 문구 시험은 실제 모델 행동의 증명 아님. PST-006에서 확인

### PST-003 합격 뒤 개선

- 선행: 시작 승인. PST-001과 독립
- 변경: `crates/hive-core/src/autonomous_loop.rs`, 같은 파일의 시험, `crates/hive-cli/src/autonomous_loop.rs`의 `USAGE`
- 자료 형식: `LoopBudget`에 `after_pass` 추가. 값은 `stop`(기본)과 `improve`. 기본값은 직렬화 생략으로 옛 입력의 지문 유지
- `stop_condition_with` 순서:

```text
passed = 실패 항목 0건이고 심각한 비평 0건
passed이고 after_pass = stop    -> Passed (현재 동작 유지)
되돌릴 수 없는 단계, 사용량 하한, 시간, 반복 수 -> 지금 순서 유지
after_pass = improve이고 passed -> RepeatedFailure 검사 생략
Plateau 검사                    -> 현재 동작 유지
```

- `RepeatedFailure` 검사 생략 이유: 실패 목록이 빈 합격 반복을 같은 실패의 반복으로 잘못 판정하는 문제 방지
- 보고서: `morning_report`에 합격한 반복 중 총점이 가장 높은 번호 추가. 동점이면 먼저 나온 반복. 합격이 없으면 "없음"
- 개선 중 점수가 떨어져도 자동 되돌리기 없음. 보고서의 번호와 루프 브랜치 기록으로 사람이 선택
- 확인: `cargo test -p hive-core autonomous_loop`
  - 기본값의 첫 합격 정지와 옛 입력 지문 불변
  - `improve`의 합격 뒤 계속, 점수 정체 때 `Plateau`
  - 연속 합격에서 `RepeatedFailure` 0건
  - 합격 뒤 시간·반복 수·사용량 하한 정지

### PST-004 휴식 기록

- 선행: PST-003. 같은 파일의 순차 변경
- 변경: `LoopRun`에 선택 필드 `rest`, `hive loop record`에 `rest`와 `wake` 사건 추가

```json
{"event":"rest","reason":"CI 완료 대기","next":"실패한 시험 확인","wake_at_unix_seconds":1798010000}
{"event":"wake"}
```

- 조건: 진행 중 반복이 없을 때만 `rest` 허용. `reason`과 `next`는 1–400자, 깨어날 시각은 현재보다 뒤이며 최대 12시간. 루프 마감보다 늦은 시각 거부
- 휴식 중 `continued` 거부, `wake`로 해제. 예정보다 이른 `wake` 허용. 중복 `rest`와 휴식 없는 `wake` 거부
- 시간 예산: 휴식 시간을 `paused_seconds`에 더해 작업 시간에서 제외
- 중지: `hive loop stop`은 휴식 해제와 취소를 함께 저장
- `status`: 이유, 다음 행동, 깨어날 시각, 지난 여부 표시. Hive의 자동 깨우기 없음, 호스트가 담당
- 확인: 위 허용·거부 경로, 재시작 뒤 `status` 복원, 휴식 전후 작업 시간, 옛 상태 파일 읽기 시험

### PST-005 호스트 안내

- 선행: PST-001–PST-004
- 변경: `crates/hive-cli/src/autonomous_loop.rs`의 `guidance`, 관련 한국어·영어 사실 문서
- Claude: `/goal` 조건 예시와 점수표 연결, 대기 때 감시 또는 `/loop`
- Codex: PST-001에서 확인한 버전과 기능만 안내. "예약 기능 미확인" 문구는 확인 결과에 맞춰 수정
- 공통: 로컬 PC의 잠자기와 앱 종료 때 중단 가능성, 승인 대기 가능성, 사용량 증가 경고
- 확인: 안내 출력 시험, 미확인 기능의 지원 주장 0건, 제공자 `deny` 정책 유지

### PST-006 실제 수용

- 선행: PST-005와 사용량 여유
- 장면: 작은 정적 페이지 개선. 최대 반복 6회, 작업 시간 1시간, 사용량 하한 20%, 정체 2회, `after_pass: improve`
- 실행: Claude 대화형 세션 1회, `gpt-6.1-terra` medium의 Codex 작업자 1회. 각 실행에 5분 휴식 1회 포함
- 합격 기준:
  - 첫 합격 뒤 추가 반복 1회 이상
  - 휴식 기록의 다음 행동부터 재개
  - 정체 또는 예산에서 정지, 범위 밖 변경 0건
  - 승인 없는 push·병합·게시 0건
- 비교: 일반 `autonomous-workflow` 1회와 점수, 시간, 토큰 기록. 1회 비교는 일반적 품질 향상의 증명 아님
- 미실행 운영체제와 호스트는 미검증으로 기록

## 실행 순서와 마감

1. PST-001과 PST-003 병행 가능
2. PST-002와 PST-004 병행 가능
3. PST-005 뒤 PST-006
4. 단계마다 PR 1개, 병합은 하나씩
5. 마지막 확인: `python scripts/dev-check.py quick`, 사본 일치, 실제 수용 기록

되돌리기: `after_pass`와 휴식 기록은 선택 기능. 문제 때 Skill 안내를 먼저 제거하고 기본 `stop` 유지.

## 남은 결정

- 0.17.0 정식판 출시 뒤 정확한 버전 번호 지정과 시작 승인. 0.17.0 범위 제외 확정
- 그 밖의 설계 질문 0건. PST-001 결과에 따른 대체 경로는 위 표에 확정
