# 인계: 0.17.0 마무리

> 작성: 2026-12-21, 계획 세션(유지관리자와 함께)
> 대상: 이 파일만 받고 시작하는 새 세션
> 기준: `develop` `ad02edb52` 이후, PC 설치판 `0.17.0-test.24`

이 파일을 받은 세션의 작업 순서: 아래 순서 그대로. 이 파일과 저장소 지침(`AGENTS.md`, `.agents/directives/`)이 어긋나면 지침 우선, 어긋난 점은 유지관리자에게 보고.

## 1. 목표와 경계

**목표:** 0.17.0의 정식판 출시 준비 완료. 정식판 출시 자체는 유지관리자 승인 필요라서 준비까지만.

**구조 변경 금지 규칙 폐기(유지관리자 결정 2026-12-21).** 처음 이 파일에 적은 "0.17.0에서는 큰 구조 변경·새 기능 금지" 규칙은 무효. 이유: 0.17.0에 이미 큰 변경 다수. 큰 변경이 필요하면 이번 버전에 함께 실어 사용자가 바뀐 모습을 한 번만 겪게 하는 것이 목적(다음 버전으로 미루면 두 번). 적용 범위:

- 파일 나누기·모듈 이동·이름 바꾸기 같은 구조 변경도 0.17.0 범위 안
- 예: PR #532(AI 에이전트 프롬프트 생성기를 한 곳으로 합침)는 0.17.0에 포함
- 새 기능도 계획에 등록하면 0.17.0 범위 안(예: OV170-232 macOS·Linux 사용량 감시기)
- [재작성 계획](../plans/active/solid-rewrite.md) 전체를 0.17.0 정식판 앞으로 옮길지는 따로 결정. 결정 전까지 그 계획의 0단계(`CONSTRAINTS.md`, CI 톱니)는 시작 보류

새 코드는 거대 파일(예: `crates/hive-cli/src/user_install.rs` 17,736줄)을 더 키우지 않도록, 가능하면 작은 새 모듈에 둠.

**지침 준수는 평소 그대로.** 이 세션에 "관례·지침 무시" 허용은 없음. 그 허용은 유지관리자가 재작성 단계에서 직접 부여. 이 파일의 허용 부여도 없음.

## 2. 할 일(순서대로)

### 2.1 최우선: 사용량 감시기 멈춤 수정 확인(OV170-230, 기한 2026-12-27 15:00 KST)

- 이슈 [#484](https://github.com/gvm1229/aigent-hive/issues/484)(열림), 수정 PR #486은 병합 완료
- 완료 기준([CURRENT](CURRENT.md)): 수정이 든 번호 시험판 공개, 유지관리자 PC 설치(백업 먼저), 새 판으로 24시간 끊김 없는 측정 확인
- 먼저 #484 댓글과 [CURRENT](CURRENT.md)로 어디까지 됐는지 확인. `0.17.0-test.24`에 수정이 들었는지, 24시간 확인이 시작됐는지 보고 남은 단계만 진행

### 2.2 새로 발견: 사용량 보호 급한 수정(0.17.0 범위)

자세한 근거: [사용량 계획](../plans/active/usage-measurement-and-variability-audit.md) 2.3, 3.4, 4.1.

증상: Claude 데스크톱 앱에서는 사용량이 넉넉해도 하위 에이전트·새 세션 시작이 늘 막힘(`hive.usage-unknown-automatic`). 2026-12-21 이 PC(Windows 11, `0.17.0-test.24`)에서 재현 확인.

원인(끊긴 선 3개):

1. 훅은 `~/.hive/runtime/usage-guard/tools/claude.json`만 읽음(`crates/hive-cli/src/usage_guard_tools/reading.rs`, `hook.rs`의 `decide`). `hive usage relay`는 프로젝트의 `.hive/runtime/usage-guard/targets/.../relayed/`에 씀. 데스크톱 앱에는 상태 줄이 없어서 훅이 읽는 파일이 아예 없음
2. `crates/hive-cli/src/main.rs`의 `usage` 연결 목록에 `authorize`·`exception`이 빠져 있어 "usage requires the check or probe-native action"으로 실패
3. `hive usage session --action disable`이 성공이라 답하지만, 훅의 `decide()`는 세션 설정(`control.json`)을 읽지 않는 상태

0.17.0에서 고칠 범위(이것만):

- 위 3개 수정
- 규칙 변경(유지관리자 결정 D2, "사용량 보호는 돕는 기능이며 일을 막으면 안 됨"):
  - 측정 실패(모름)에도 자동 작업 **통과**. 한 줄 알림만
  - 멈추는 조건은 하나뿐: 실제로 잰 값이 사용자가 정한 선을 넘었고, 그 창이 아직 초기화 전이며, 그 일이 자동 작업일 때
  - 직접 시킨 일은 늘 통과
- 위 규칙을 시험으로 고정: 모름이면 통과, 선 안쪽이면 통과, 선을 넘었고 초기화 전이며 자동 작업일 때만 멈춤, 세션 끄기의 실제 적용
- 결함마다 먼저 빨갛게 되는 시험을 만들고 고침

금지(2026-12-21 유지관리자 결정 D4): Claude 구독 로그인 토큰을 Anthropic 앱 밖에서 쓰는 모든 것. 사용량 주소 읽기(C1)도 포함. Anthropic 규칙이 바뀌기 전까지 유지. C1 없이 쓸 대안과 0.17.0 추천 범위는 [사용량 계획](../plans/active/usage-measurement-and-variability-audit.md) 4.3. relay는 축소해 남김(2026-12-22 결정 D5, 4.3의 A4): 저장 위치를 훅이 읽는 곳으로 합치고, Hive 자동 반복의 반복 시작 때만 에이전트가 한 번 옮김. 옮기지 않아도 통과.

0.17.0에서 하지 않는 것: 지침의 제공자 API 문장 고치기, `StopFailure` 기록(A3), Anthropic 기능 요청. 모두 0.17.0 뒤.

이 PC의 임시 상태: 2026-12-21에 Claude 사용량 보호 방식을 `auto`에서 `hard-cap`으로 바꿔 막힘을 피해 둠(모든 Claude 세션에 적용). 바꾸기 전 설정 백업은 `F:\hive-backups\2026-12-21-usage-guard-mode\user-setup.yml`. 위 수정이 든 시험판이 이 PC에 설치되고 하위 에이전트 시작이 되는 것을 확인한 뒤 되돌림:

```
hive usage-guard set --mode auto --tool claude
```

### 2.3 0.17.0 남은 항목

[CURRENT](CURRENT.md)의 `HIVE:PLAN-STATE`(2026-12-21: 168/197 완료)와 [활성 계획](../plans/PLAN.md)을 기준으로 진행.

- `agent-owned`: `OV170-008`, `OV170-009`, `OV170-010`, `OV170-088`, `OV170-089`, `OV170-090`, `OV170-230`, `OV170-209`, `OV170-224`, `OV170-103`, `OV170-174`, `OV170-162`, `OV170-185`, `OV170-186`
- `awaiting-user-authority`: `OV170-011`, `OV170-201`
- `awaiting-external-evidence`: `OV170-014`, `OV170-053`, `OV170-022`, `OV170-031`, `OV170-032`, `OV170-051`, `OV170-203`, `OV170-204`, `OV170-217`, `OV170-160`, `OV170-167`, `OV170-180`, `OV170-169`
- Q4·Q5 결정([ADR-0031](../decisions/ADR-0031-agent-led-restore-and-migration.md)): OV170-209·OV170-224 구현. PR #528(OV170-209)·#529(옛 형식 자료 AI 에이전트 프롬프트)가 2026-12-21에 병합 완료. 남은 부분만 확인 후 진행
- 업데이트 경로 감사의 정식판 전 필수 결함: [감사 계획](../plans/active/0.17.0-update-path-audit.md)

### 2.4 정식판 준비

- 위가 끝나면 번호 시험판 공개 → 이 PC 설치(백업 먼저) → 확인
- 정식판 tag·`main` 통합·정식판 게시는 유지관리자 승인 필요. 준비 상태와 남은 확인을 정리해 질문

## 3. 0.17.0 뒤로 미룬 것(손대지 말 것)

| 일 | 문서 |
| --- | --- |
| 코드베이스 재작성(SOLID·깊은 모듈), `CONSTRAINTS.md`·`docs/dont-do.md`·`GLOSSARY.md`, CI 톱니, 지침 내용 고치기 | [재작성 계획](../plans/active/solid-rewrite.md) |
| Claude 사용량 직접 측정(C1, CodexBar 방식, 결정 D3), relay·authorize 폐기, 주소 변경 대비 | [사용량 계획](../plans/active/usage-measurement-and-variability-audit.md) |
| "변수 많은 기능" 점검(무른 근거·코드에 박은 판단·끊긴 선 찾기) | [사용량 계획](../plans/active/usage-measurement-and-variability-audit.md) 5절 |

## 4. 일하는 방식

- 작업마다 `develop`에서 작업 브랜치, PR로 병합([개발 작업 방식](../../.agents/directives/references/development-workflow.md))
- 사용자 PC 자료를 지우거나 덮어쓸 수 있는 단계 전에는 `F:\hive-backups\<날짜>-<이름>\`에 백업하고 확인
- 커밋 메시지·PR 본문에 AI 작성 표시 금지
- 끝나면 [CURRENT](CURRENT.md)를 갱신하고, 다음 세션을 위해 이 파일을 새 상태로 고침
