# Optional host-native hook consent contract

## 적용 조건

Hive hook의 목적: supported host-native event를 통한 선택적 data-integrity guard.
Orchestration, subagent spawn, memory capture 또는 continuation 소유권 없음.

| Current owner·event evidence | Hook 동작 |
| --- | --- |
| `host-native` + exact event `supported` | capability별 preview와 명시적 승인 뒤 선택적 projection |
| `host-native` + event `best-effort|unsupported|unverified` | 질문·승인·artifact 0건; 기존 artifact inert |
| `host-native` + event claim 없음 | 질문·승인·artifact 0건; 기존 artifact inert |
| 명시적 OMX·OMC owner | 질문·승인·artifact 0건; 기존 artifact inert |
| 기존 external pinned owner | 질문·승인·artifact 0건; 기존 artifact inert |

모든 hook 거절 시에도 setup 성공. Hook 없이 verified host-native capability만 사용하는
지원 상태 유지. `approved_fallback_hooks`, `approved_fallback_hooks_file` 같은 schema
field는 0.8.x compatibility 이름; v0.9 activation authority는 exact supported
host-native hook event.

## Descriptor와 content digest

승인 화면의 exact 항목: capability, event, project-local path, executable command,
content digest. 설치 descriptor: 다음 field만 포함한 RFC 8785 JCS object의 UTF-8 bytes와
후행 LF 1 byte.

```json
{
  "schema_version": 1,
  "capability": "protect-hive-owned-state",
  "event": "PreToolUse",
  "path": ".hive/hooks/protect-hive-owned-state",
  "command": "hive hook --capability protect-hive-owned-state --event PreToolUse --capabilities .hive/runtime/current-capability-resolution.json --output json"
}
```

```text
descriptor_bytes = UTF-8(RFC 8785 JCS(descriptor)) || LF
content_digest = "sha256:" + lowercase_hex(SHA-256(descriptor_bytes))
```

`content_digest`: 승인 preview와 실제 설치 bytes의 결합.

모든 승인 command의 live capability evidence 경로:
`.hive/runtime/current-capability-resolution.json`. Setup의 이 파일 또는
`.hive/runtime/` directory 생성·추적 0건. Host adapter의 non-Stop 호출 직전 active
host catalog와 public executable probe 재정규화, 호출 뒤 제거. `.hive/.gitignore`의
`/runtime/` 규칙에 따른 commit·release bundle·backup·setup artifact 제외.

## Consent digest와 ledger

Hook approval payload: `consent_version`, `capability`, `event`, `path`, `command`,
`content_digest`, UTC-seconds `approved_at`. `consent_digest` 제외 후 RFC 8785 JCS
canonicalization.

```text
consent_digest = "sha256:" + lowercase_hex(
  SHA-256(UTF-8(RFC 8785 JCS(approval_without_consent_digest)))
)
```

Ledger 위치: `.hive/config/approved-hooks.yml`. Current supported host-native resolution의
`detection: available`과 full-object `resolution_evidence_digest` 고정. Field 하나의
변경도 기존 승인 무효.

## Activation gate

`hive hook`의 non-Stop 실행 직전 재검증:

1. exact `.hive/runtime/current-capability-resolution.json`, non-symlink regular file,
   60초 이하 수정 시각
2. fresh resolution의 installed host 일치와 full-object evidence digest
3. `resolved_owner: host-native`
4. requested event의 exact `support: supported`
5. installed consumer target과 ownership 경계, target-relative symlink ancestor 부재
6. ledger의 `detection: available`, resolution digest와 approval binding
7. capability·event·path·command·consent digest
8. 설치 descriptor exact bytes와 content digest

다음 상태는 hook event input 조회 전 `decision: allow`, `active: false`의 inert 종료:

- external owner
- exact event의 `best-effort|unsupported|unverified`
- missing event claim
- runtime capability surface의 `absent`
- 승인 없는 compatibility entrypoint

Missing·stale·future·malformed·unsafe live evidence: protected target mutation 없이 neutral
allow 또는 verification diagnostic. Installed
`.hive/config/capability-resolution.yml`: setup·validation 기록 전용; live activation
evidence 대체 불가.

## Typed non-Stop 동작

승인과 activation gate를 모두 통과한 non-Stop hook만 typed JSON input 조회.

| Capability / event | 검증된 동작 |
| --- | --- |
| `protect-hive-owned-state` / `PreToolUse` | Hive protected path의 destructive operation만 `active:true` block |
| `update-integrity-guard` / `PreToolUse` | `update|migrate`의 dry-run·backup·staged validation 누락만 block |
| `derived-state-invalidation` / `PostToolUse` | canonical knowledge·team·run 변경 뒤 derived index stale marker의 멱등 생성 |
| `checkpoint-reminder` / `PreCompact` | `.hive/runs/**/STATUS.md` checkpoint 유무의 non-blocking result |

승인된 non-Stop hook의 malformed·unsafe input 또는 실행 오류: diagnostic, exit `0`,
`decision: allow`, `active: false`. 유효한 typed input에서 protected mutation 또는 update
safety gate 누락 확인 시에만 `active: true`, `decision: block`.

## Stop fast path

`Stop` handler: runtime evidence, approval, installed state, input, tamper 또는 owner
detection 조회 0건. 항상 exit `0`, `decision: allow`, `active: false`.

금지 결과:

- `decision: block`
- `continue`
- continuation prompt
- host·model·subagent 재호출
- recursive execution loop

`checkpoint-reminder` / `Stop` descriptor의 역사적 schema compatibility와 무관한
neutral handler 동작 불변.

이 금지는 동의로 설치하는 `hive hook` 대상. Hive 플러그인의 세션 작업 폴더 `Stop` 훅
(`hive workspace hook stop`)은 아래 OV170-048·049 명시 예외로 1회 계속 허용(유지관리자 승인
2026-11-29).

## 철회와 installed validation

새 setup answer의 기존 hook 승인 제거:

1. `--dry-run`: 제거 대상 Hive-owned ledger와 descriptor를 `changed_paths`에 표시,
   target 변경 0건
2. `--apply`: installed answer, supported host-native resolution evidence, consent digest,
   exact ledger·descriptor bytes의 prior approval binding 재검증 뒤 해당 artifact만 제거
3. `.hive/hooks/` 인접 user·foreign file의 byte-for-byte 보존
4. 철회 command의 이후 호출: input read 없는 inactive allow

`--validate`: version parity, setup answer·capability schema, cross-file config,
Skill/hook ledger·digest, descriptor bytes, role definition, protected canonical seed와 shared
marker의 결합 검증. Required artifact 누락·변조 또는 supplied capability mismatch:
target mutation 0건, exit `5` verification failure.

## Capability 경계

허용 capability:

- `protect-hive-owned-state`
- `update-integrity-guard`
- `derived-state-invalidation`
- `checkpoint-reminder`

Hook 금지 기능:

- `UserPromptSubmit` classification
- prompt rewrite
- Skill activation
- orchestration 또는 subagent spawn
- automatic memory ingestion
- dispatch·retry·continuation decision

명시 예외(0.16.0, OV160-027): Claude 플러그인 선언의 `UserPromptSubmit` 지식 조회 훅 1개.

- 동작: 요청 글로 Hive 지식을 읽기 전용 조회(상위 5개, 4KiB), `additionalContext`로만 전달
- 응답 언어 줄(0.17.0, OV170-242): 저장된 응답 언어와 "다른 언어 메시지로 바뀌지 않음"을 맨 앞 한 줄로 추가. 조회 결과가 없거나 Wiki가 꺼져도 출력, 사용자 설정이 없으면 출력 없음. `HIVE_RULE_REMINDER=off`로 이 줄만 끄기
- 금지 유지: 요청 분류·문장 변경·차단·Skill 실행·기억 저장·요청 글 보관
- 동의: 기본 활성. 갱신 안내에 고지, `HIVE_KNOWLEDGE_PROMPT_CONTEXT=off` 또는 플러그인 비활성화로 끄기
- 근거: 지침만으로는 Agent의 작업 전 조회 누락을 막지 못한 실제 사례([OV160-027](../research/overhaul/OV160-027.md))
- 계약 시험: 예외 파일 1개의 응답 형식과 금지 항목 고정

명시 예외(0.17.0, OV170-031·080): Claude·Codex 플러그인 선언의 `SessionStart` 프로젝트 맞추기 훅 각 1개.

- 동작: `.hive/`가 있는 프로젝트만 `hive project sync --hook claude`(Codex는 `--hook codex`) 실행. 범위 안 새 판이고 겹치는 수정이 없을 때만 인증된 기준 3자 비교로 Hive 파일과 `.hive/project.lock` 갱신. 한 줄 안내만 출력, 자동 커밋 없음
- 건너뛰기: rebase·merge 도중, Hive 파일에 커밋하지 않은 수정이 있을 때, 겹치는 수정이 있을 때. 범위 밖·오래된 전역 Hive는 경고만
- 금지 유지: `.hive/` 없는 폴더의 쓰기·질문·설치 권유, 요청 분류·문장 변경·차단·Skill 실행, 다른 에이전트 CLI 호출(Antigravity `agy` 포함)
- 동의: 기본 활성. `HIVE_PROJECT_SYNC=off` 또는 플러그인 비활성화로 끄기
- 미리 보기 브라우저 안내(OV170-367): Codex 훅만 사용자 설정의 브라우저와 여는 명령을 `additionalContext`로 추가. 화면 표시·파일 쓰기 없음, `.hive/` 없는 폴더에서도 동작. 설정이 없거나 앱 내장 브라우저를 고르면 출력 없음
- Codex 한 번 확인: Codex는 플러그인 훅을 처음 실행하기 전에 신뢰 여부 1회 확인. 승인해야 자동 맞추기가 돌고, 거절하면 `hive project sync --target <프로젝트>`를 손으로 실행
- 근거: 전역 Hive만 업데이트하면 프로젝트가 따라오게 하라는 유지관리자 결정([0.17.0 계획](../plans/active/0.17.0-project-sync.md))
- 계약 시험: `.hive/` 없는 폴더 쓰기 0건, 훅 명령 1개 고정

명시 예외(0.17.0, OV170-048·049): Claude 플러그인 선언의 세션 작업 폴더 훅 4개(`SessionStart`, `PreToolUse`, `Stop`, `SessionEnd`).

- 동작: `hive workspace hook <event>`. 세션 시작에 규칙 1 안내 또는 규칙 2 질문 안내를 `additionalContext`로 전달하고 폴더 바로 아래 이름 목록을 `~/.hive/runtime/workspace-sessions/<세션>.json`에 기록. `Write|Edit|NotebookEdit|Bash|PowerShell` 직전에는 사용자 폴더 세션의 사용자 폴더 바로 아래 새 항목만 거부(셸 명령은 명령 글자에서 만들어질 경로로 판단, OV170-087)
- 턴 끝(`Stop`): 시작 목록에 없던 새 항목이 있을 때만 1회 계속시켜 사용자에게 알리고 옮길지 질문하게 함. 같은 항목 재알림 없음, `stop_hook_active`이면 동작 없음. `SessionEnd`는 그 세션 기록만 삭제
- 승인: 세션 끝 질문용 1회 `Stop` 계속(`decision: block`)은 유지관리자 승인(2026-11-29) 예외([OV170-049](../research/overhaul/OV170-049.md)). 위 `Stop` 빠른 경로의 금지 결과는 이 1회 질문 외에 그대로 유지
- 금지 유지: 항목 이동·삭제, `direct`·`project`·`.hive/` 프로젝트 폴더의 차단·안내·기록, 요청 분류·문장 변경·Skill 실행·다른 에이전트 CLI 호출
- 동의: 기본 활성. `HIVE_WORKSPACE_GUARD=off` 또는 플러그인 비활성화로 끄기
- 근거: 사용자 폴더 아래 작업 결과 누적 문제와 유지관리자 결정([0.17.0 세션 작업 폴더](../plans/active/0.17.0-home-workspace.md))
- 계약 시험: 훅 명령 4개와 `PreToolUse` 대상 도구 고정, 이동·폴더 삭제 코드 0건

명시 예외(0.17.0, OV170-319): Claude 플러그인 선언의 작업 폴더 답 저장 훅 1개(`PostToolUse` 대상 `AskUserQuestion`).

- 동작: `hive workspace hook answer`. 세션 시작 훅이 준 질문 문장과 선택지 세 개가 그대로일 때만 사용자가 고른 답을 `~/.hive/config/folder-workspaces.toml`에 저장하고, 다시 읽은 결과를 `additionalContext`로 전달
- 이유: 샌드박스가 켜진 에이전트 셸은 `~/.hive`에 쓸 수 없어 세션마다 같은 질문 반복. 샌드박스 예외와 권한 허용 목록 추가 0건
- 읽는 값: 훅 입력의 세션 ID, 질문과 선택지, 도구 결과의 답. 다른 질문과 답의 저장 0건
- 쓰기: 위 설정 파일, `workspace`를 고른 Git 저장소의 `.git/info/exclude` 한 줄. 저장 실패 때는 세션 기록에 고른 답만 추가
- 금지 유지: 차단·거부·입력과 결과 변경, 뜻을 추측하는 분류, Skill 실행, 다른 에이전트 CLI 호출
- 실패: 종료 코드 0. 사용자 터미널용 한 줄 명령을 한 번 안내, 그 세션의 재질문 없음
- 동의: 기본 활성. `HIVE_WORKSPACE_GUARD=off` 또는 플러그인 비활성화로 끄기
- Codex·Antigravity: 훅 등록 없음. 에이전트가 `hive workspace set`을 한 번 실행
- 근거: [OV170-319](../research/overhaul/OV170-319.md)
- 계약 시험: 훅 명령과 대상 고정, 도구 입력의 답을 읽는 코드 0건

명시 예외(0.17.0, OV170-076 S16): Claude 플러그인 선언의 규칙 상기 훅 2개(`PreToolUse` 대상 `AskUserQuestion`, `SessionStart` 대상 `startup|compact`).

- 동작: `hive knowledge rule-reminder`. 질문 도구 호출 때와 압축 뒤 세션 시작 때 승인 경계·자기완결 질문 한 줄과 고정 규칙을 `additionalContext`로 추가. 압축 뒤에는 저장된 응답 언어 줄이 맨 앞(OV170-242)
- 새 세션 시작(`startup`)에는 호스트 메모리 질문이 남아 있을 때만 한 번 안내(OV170-076 S19)
- 쓰기: 호스트 메모리 안내를 보였다는 표시 1건(`.hive/state/host-memory.json`). 고정 규칙이 질문과 낱말 2개 이상 겹칠 때 하루 단위 횟수(`.hive/state/rule-reminder-counts.json`, S7). 질문 내용·대화 기록 미저장
- 금지 유지: 차단·거부(`permissionDecision`)·입력 변경, 요청 분류, Skill 실행, 다른 에이전트 CLI 호출
- 동의: 기본 활성. `HIVE_RULE_REMINDER=off` 또는 플러그인 비활성화로 끄기
- 근거: 규칙 부패 대책의 결정 시점 상기([OV170-076](../research/overhaul/OV170-076.md) 결정 18)
- 계약 시험: 훅 명령과 대상 고정, `PreToolUse` 첫 항목은 작업 폴더 훅

명시 예외(0.17.0, OV170-053 수정 3): Claude 플러그인 선언의 사용량 모니터 훅 2개(`UserPromptSubmit`, `PreToolUse` 대상 `*`).

- 동작: `hive usage monitor hook --host claude --event <이벤트>`. 사용자가 시킨 요청과 도구 실행은 하한 아래에서도 그대로 진행하고 안내 한 줄만 표시. 하위 에이전트나 새 세션을 시작하는 호출만 판정하며, 잰 값이 하한 이하이고 그 한도가 초기화 전일 때 그 호출 하나만 거부
- 통과: 기록 없음, 사용량 모니터 비활성, 이 세션의 확인 해제, Claude 미선택, 하한 위
- 읽기 대상: 사용자 루트 사용량 기록 1개뿐. 요청 글·도구 입력 미저장, 자격 증명·토큰 읽기 없음
- 금지 유지: 요청 분류·문장 변경·입력 변경·Skill 실행·다른 에이전트 CLI 호출
- 동의: 대상은 사용량 모니터를 켠 사용자뿐. `HIVE_USAGE_MONITOR_HOOK=off` 또는 플러그인 비활성화로 끄기
- 근거: [ADR-0032](../decisions/ADR-0032-usage-monitor-only.md)
- 계약 시험: 훅 명령과 대상 고정, 끄기 스위치 존재, 외부 프로세스 실행·입력 변경 코드 0건

명시 예외(0.17.0, OV170-468): Claude·Codex 플러그인 선언의 남은 일 확인 훅 각 1개(`Stop`).

- 동작: `hive run open-work hook --host <호스트>`. 이 세션이 `hive run open-work`로 알려 준 계획과 기록을 턴 끝마다 다시 확인. 시작할 수 있는 일이 남으면 목록과 함께 계속(`decision: block`)
- 한도: 같은 목록 2회, 한 턴 전체 6회, 하루 30회. 넘으면 계속하지 않고 남은 일을 사용자에게 한 줄로 표시. 이미 알린 목록은 다음 턴에도 휴식
- 양보: 사용자의 중단, 사용자 말에 따른 `--off`, 사용량 모니터의 마무리 요청(단계 2·3), 확인하지 못한 조건만 남은 때, 기록을 쓸 수 없는 때, 다른 저장소의 폴더, 없어진 계획이나 기록, 훅 자신의 실패
- 지휘 세션이 하루 동안 확인 명령을 실행하지 않은 때만 실행하라고 하루 1회 안내
- 읽는 값: 훅 입력의 세션 ID·폴더·`stop_hook_active`·하위 에이전트 여부. 대화 원문·마지막 답변·대화 기록 파일 읽기 없음
- 저장: `~/.hive/runtime/open-work/`의 세션별 작은 파일(계획과 기록의 경로, 횟수). 하루 지난 확인은 무시
- 승인: 유지관리자 2026-12-29 "모두 권장대로"(할 일이 남았는데 쉬려고 하면 막기를 제품에 넣기). "맡기기"를 훅으로 시작하지 않는 2026-12-28 결정은 그대로
- 금지 유지: 승인·멈춤 조건·사용량 한도의 완화, 요청 분류, Skill 실행, 다른 에이전트 CLI 호출. Antigravity에는 등록 없음(`OV170-028`)
- 동의: 기본 활성. `HIVE_OPEN_WORK_HOOK=off` 또는 플러그인 비활성화로 끄기. Codex는 새 훅 정의의 신뢰 확인 1회 필요
- 계약 시험: 훅 명령과 한도 고정, 대화 읽기 코드 0건

명시 예외(0.17.0, OV170-239): Claude·Codex·Antigravity 플러그인 선언의 자동 인계 훅 각 2개(`SessionStart`, `Stop`).

- 동작: `hive run auto-handoff hook --host <호스트> --event <이벤트>`. 답변 종료 때 Git 상태(브랜치·커밋·바뀐 파일)가 지난 기록과 다를 때만 `~/.hive/runtime/handoffs/`의 쪽지 1개 교체. 같은 호스트의 진행 중 run이 1개면 `HANDOFF.md` 표시 구간과 `STATUS.md` 순번·시각도 저장
- 세션 시작: 저장된 쪽지를 지시가 아닌 자료로 전달(2,000자 이하). 14일 지난 쪽지 제외
- 읽는 값: 훅 입력의 폴더·세션 ID·시작 이유. 대화 원문·마지막 답변·대화 기록 파일·도구 출력 읽기 없음
- 금지 유지: `decision`·`continue`를 통한 계속 실행·차단, run 상태·통과 기준 변경, `.hive/` 생성, 요청 분류, Skill 실행, 다른 에이전트 CLI 호출. Antigravity `Stop`은 항상 `{}`
- 실패: 종료 코드 0, 세션마다 한 줄 알림 1회
- 동의: 기본 활성. `HIVE_AUTO_HANDOFF=off` 또는 플러그인 비활성화로 끄기. Codex는 새 훅 정의의 신뢰 확인 1회 필요
- 근거: 사용자가 말하지 않아도 작업마다 인계하라는 유지관리자 요구([OV170-239](../research/overhaul/OV170-239.md))
- 계약 시험: 훅 명령 고정, 계속 실행·대화 읽기 코드 0건

명시 예외(0.17.0, OV170-258·441): 세 호스트 플러그인 선언의 마무리 알림 훅 각 1개(Claude `PostToolBatch`, Codex `PostToolUse`, Antigravity `PreInvocation`).

- 동작: `hive usage monitor remind --host <호스트> --event <이벤트>`. 저장된 사용량 값이 정한 단계에 닿았을 때만 줄이기·마무리·유료 사용 확인을 부탁하는 글을 `additionalContext`(Antigravity는 `injectSteps`의 `systemMessage`)로 추가. 같은 단계는 세션당 한 번, 마무리와 유료 사용 단계는 작업이 이어지는 동안 10분마다 다시
- 성격: 부탁이며 강제 아님. 사용자가 계속하라고 하면 그 말이 우선이고, `hive usage monitor continue --session <id>` 뒤에는 그 세션의 초기화 전까지 같은 알림 0건. 같은 명령이 사용량 훅의 새 세션·하위 에이전트 보류도 해제(OV170-298)
- 읽는 값: 훅 입력의 세션 ID·하위 에이전트 ID·폴더, Antigravity의 모델 이름과 호출 순번, 저장된 사용량 기록. 요청 글·도구 입력·도구 결과의 저장과 판단 없음
- 쓰기: 세션마다 `~/.hive/runtime/usage-reminders/`의 기록 1개(단계와 시각, 세션 ID는 지문만). 14일 지난 기록은 자동 삭제
- 금지 유지: `decision`·`permissionDecision`·`continue`·`terminationBehavior` 출력, 입력 변경, 요청 분류, Skill 실행, 다른 에이전트 CLI 호출
- 실패: 빈 답 `{}`과 종료 코드 0
- 동의: 사용량 모니터를 켠 사용자에게 기본 활성. 설정 질문, `HIVE_WRAP_UP_REMINDER=off` 또는 플러그인 비활성화로 끄기
- Codex: 사용자의 훅 허락 뒤에만 실행. 허락 안내는 기존 안내(OV170-402) 하나로 처리. `PostToolUse`의 종료 코드 2는 도구 결과를 바꾸므로 명령 끝의 `|| exit 0`으로 항상 0. Windows는 `commandWindows`로 `cmd` 실행
- Antigravity: 턴의 첫 모델 호출(`invocationNum == 0`)과 다른 모델 묶음의 값에는 빈 답
- 근거: 한도를 다 쓰기 전에 AI 에이전트에게 마무리를 부탁하라는 유지관리자 요구([OV170-258](../research/overhaul/OV170-258.md))
- 계약 시험: 호스트마다 훅 명령 1개 고정, 도구·요청·턴을 멈추는 출력 0건

명시 예외(0.17.0, OV170-263): Claude 플러그인 선언의 세션 제목 훅 1개(`UserPromptSubmit`).

- 동작: `hive session title-hook`. 사용자 메시지가 `/aigent-hive:orchestrator`나 `/orchestrator`로 시작할 때만 `sessionTitle`로 제목 앞에 `[orchestrator] ` 추가. 이미 붙은 제목은 그대로 유지
- 제목이 입력에 없을 때: 요청 첫 줄(60자 이하), 첫 줄이 비면 폴더 이름 사용. Claude Code는 사용자나 훅이 정한 제목만 훅에 전달
- 읽는 값: 훅 입력의 메시지·제목·폴더 이름. 대화 기록 파일 읽기와 저장 없음
- 금지 유지: 차단·문장 변경·`additionalContext`, 뜻을 추측하는 요청 분류, Skill 실행, 다른 에이전트 CLI 호출
- 실패: 빈 출력과 종료 코드 0
- 동의: 기본 활성. 플러그인 비활성화로 끄기
- Codex·Antigravity: 훅 출력에 세션 이름 항목이 없어 등록 없음
- 근거: 지휘 세션을 목록에서 바로 구분하려는 유지관리자 요구([OV170-263](../research/overhaul/OV170-263.md))
- 계약 시험: 훅 명령 1개 고정, 다른 호스트의 제목 항목 0건

명시 예외(0.17.0, OV170-247): 위 Claude `PreToolUse` 사용량 훅 안의 작업자 자리 확인. 새 훅 등록 없음.

- 대상: `mcp__ccd_session__start_session`(클라우드 제외), `mcp__ccd_session__hand_off_to_session`, `isolation`이 `worktree`·`remote`인 `Agent`·`Task`
- 동작: 지휘 등록한 세션이 `launching` 상태의 번호표나 `hive-slot: read-only` 줄 없이 시작하면 그 호출만 `permissionDecision: deny`로 거부. `continue: false` 없음, 턴 유지
- 등록하지 않은 세션: 거부 0건. 네 번째 시작부터 `systemMessage` 한 줄
- 읽는 값: 훅 입력의 폴더·세션 ID, 작업자 시작 호출의 작업 안내. 작업 안내는 번호표와 읽기 전용 줄 찾기에만 사용, 저장 0건
- 쓰기: 자리 기록 폴더의 `starts/`에 세션별 시작 횟수(세션 ID는 지문만). 7일 지난 파일은 다음 쓰기 때 삭제. `.hive/`가 없는 일반 폴더의 쓰기 0건
- 금지 유지: 작업자 시작·예약의 대행, 입력 변경, 요청 분류, Skill 실행, 다른 에이전트 CLI 호출
- 실패: 기록을 읽거나 쓰지 못하면 통과와 한 줄 알림
- 동의: 기본 활성, 사용량 모니터 설정과 무관. `HIVE_USAGE_MONITOR_HOOK=off` 또는 플러그인 비활성화로 끄기
- Codex 미지원: `PreToolUse`가 `spawn_agent`에도 실행되지만 작업 안내(`message`)가 암호화되어 번호표 확인 불가. Antigravity 미지원: 훅 문서에 새 세션을 여는 도구 부재, 지휘 Skill의 작업자 실행 대상에서도 제외
- 근거: 자리 예약 없이 시작한 작업자에 상한과 기록이 없던 빈틈([OV170-247](../research/overhaul/OV170-247.md))

다른 하네스와의 공존: Claude Code는 여러 플러그인의 훅을 함께 실행. Hive는 다른 하네스의 제거를 요구하지 않고, 다른 하네스의 설정·훅 변경 0건.

명시 예외(Antigravity 호환성): Antigravity 플러그인 루트 `hooks.json`의 비재호출 훅(`SessionStart`, `PreInvocation`, `PreToolUse`, 기록 전용 `Stop`).

- `SessionStart`: `hive project sync --hook antigravity --stdin-json`, `hive workspace hook session-start --host antigravity --stdin-json`, `hive knowledge rule-reminder --host antigravity --stdin-json`, 위 자동 인계 훅
- `PreInvocation`: `hive knowledge prompt-context --host antigravity --stdin-json` (`invocationNum == 0`에만 조회), `hive usage monitor remind --host antigravity --event PreInvocation --stdin-json`(그 뒤 호출에만 전달)
- `PreToolUse`: `write_file|edit_file|write_to_file|replace_file_content|multi_replace_file_content|run_command` 대상 `hive workspace hook pre-tool --host antigravity --stdin-json`, `ask_question` 대상 `hive knowledge rule-reminder --host antigravity --stdin-json`, `*` 대상 `hive usage monitor hook --host antigravity --event PreToolUse --stdin-json`
- `OV170-028` 준수: Antigravity용 `Stop` 재호출·계속 훅과 제3자 자동 실행 훅 추가 금지. 모든 `PreToolUse` 파일·실행 검사는 통과 시 `decision` 없이 답해 호스트 기본 권한 확인에 맡김(OV170-376). `"ask"`는 호출마다 허락 창을 띄우고, `"auto_approve"`는 허락을 건너뛰므로 둘 다 사용 금지(`ask_question` 규칙 상기만 `"allow"` 반환)

Wiki-enabled turn의 agent-reviewed memory gate: hook capability가 아닌 final response 전
Skill·CLI 계약. Current authorized task와 reviewed artifact의 bounded semantic claim만
대상. Raw transcript, hook payload, tool output, hidden prompt, secret와 runtime state의
automatic ingestion 0건.
