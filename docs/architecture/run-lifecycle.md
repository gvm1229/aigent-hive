# Durable run lifecycle

## 소유 경계

- Hive 소유: `.hive/runs/<run-id>/`의 tracked Markdown, evidence 검증, checkpoint·resume
  계약과 예정된 event reducer·logical scheduler·lease·receipt·cancel·team·multi-goal state
- Host 소유: model 실행, subagent 생성, native task identity와 declarative envelope 소비
- Hive 금지 범위: model call, model·subagent process spawn, provider session daemon,
  provider API·credential, `omx|omc` command 호출

현재 구현 baseline: fresh evidence로 검증된 `host-native` owner의 prepare-only dispatch.
예정된 native control plane: ADR-0019 feasibility·acceptance 전 default-off.

| Run 상태 | Owner 결정 | 부족한 필수 capability |
| --- | --- | --- |
| 현재 새 v0.9 run | `host-native` prepare-only 기본값 | `unsupported|unverified` → `host_capability_unsupported`, exit `4`, mutation 0건 |
| 신규 native orchestration | Hive control + host worker | Feasibility·ADR acceptance 전 default-off |
| 기존 run | `STATUS.md`에 고정된 owner 유지 | 중간 owner 전환 없음 |
| 기존 0.8.x external run | 고정 owner의 read-only provenance | 명시적 migration은 새 native run identity 생성 |

## Canonical artifact

```text
.hive/runs/<run-id>/
├── PLAN.md
├── STATUS.md
├── HANDOFF.md
└── evidence/
```

- `PLAN.md`: checkbox criterion ID 기준의 required acceptance 정본
- `STATUS.md`: `schemas/run-status.schema.json` 기준의 canonical JSON-compatible
  frontmatter와 exact Markdown body
- `HANDOFF.md`: 여러 active role이 공유하는 역할별 handoff envelope;
  [`role-lifecycle.md`](role-lifecycle.md)의 strict RFC 3339 `date-time` 계약
- `evidence/`: checkpoint가 참조하는 bounded local file
- Resume 정본 제외 대상: SQLite, transcript, host runtime state

Evidence locator의 exact 형식:

```text
.hive/runs/<run-id>/evidence/<safe-relative-file>#sha256:<64-lowercase-hex>
```

각 passed criterion의 `criterion_evidence` 필수. Checkpoint와 resume에서 referenced
file의 no-follow bounded read와 exact digest 재계산. Missing, unsafe, stale 또는
tampered evidence: status write·dispatch preparation 차단.

## 반복 작업

- 반복은 앱 담당: 앱의 `/goal`이나 `autonomous-workflow` Skill 사용
- Hive의 반복 상태 기록과 graph는 0.17.0에서 삭제([ADR-0037](../decisions/ADR-0037-remove-hive-loop.md))

## Fresh capability input

Checkpoint와 resume의 명시적 fresh capability JSON 필수. Capability path의
no-follow regular-file preflight, nonblocking·no-follow open, opened handle의 type·identity,
size·`mtime`·read length 안정성 검증. 미래 `mtime` 또는 60초 이상 stale evidence:
JSON parse, owner resolution·continuity, status write와 dispatch preparation 전 거부.

Required capability의 minimum support 미달: exact `host_capability_unsupported`, mutation
0건.

## Run checkpoint

`hive run checkpoint`: request, fresh capability resolution, `PLAN.md`, active role과 shared
handoff 검증 뒤 `STATUS.md` 하나의 optimistic transaction.

- 첫 status: `expected_revision: 0`; 이후 update: current revision exact match 필수
- 동일 request retry: byte-identical no-op
- 같은 revision의 다른 bytes 또는 revision 손실: conflict, write 0건
- `succeeded`: 모든 required criterion passed, failed criterion 0건, 각 pass의 verified
  evidence 필수
- Owner field: request 입력 제외; 첫 checkpoint의 fresh capability evidence에서 자동 pin

Owner pin의 full object: `host`, `host_version`, `surface`, `external_runtime`,
`resolved_owner`, `resolution_evidence_digest`, `subagent_support`. 이후 checkpoint,
resume에서 불변.

신규 `STATUS.md`와 shared `HANDOFF.md`의 첫 publish: exclusive hard-link primitive,
published inode 확인, foreign racing destination 보존, exact recovery link 또는 rollback.

## Owner continuity

Run 도중 fresh evidence와 pin 불일치 시 owner 교체 없음.

- pinned external runtime missing 또는 `unknown`: blocked, exit `3`
- pinned external runtime incompatible: unsupported, exit `4`
- host·version·surface 또는 full resolution digest drift: blocked, exit `3`
- malformed capability 또는 digest mismatch: verification failure, exit `5`
- 모든 실패: `changed_paths: []`; canonical run·role·handoff·evidence와 `.omx/.omc`
  namespace 불변

## Resume와 one-time dispatch authorization

`hive run resume`: canonical PLAN·STATUS·active role·handoff·evidence의 read-only 검증과
provider-neutral recovery data 생성. Automatic intent에서만 Git-ignored usage history와
dispatch authorization record의 bounded 갱신 허용.

| Durable state 또는 support | 결과 |
| --- | --- |
| `executing`, `verifying` + minimum support 충족 | role별 `DispatchBrief`, `prepared_only: true`, `spawned: false` |
| `executing`, `verifying` + `unsupported|unverified` | exit `4`, brief·spawn data 0건 |
| `blocked`, `usage-limited` | exit `3`, recovery data만 반환 |
| `resume-ready` | recovery data만 반환; hidden transition 없음 |
| `succeeded`, `cancelled` | terminal recovery data만 반환; continuation 없음 |

Manual intent: CodexBar와 usage runtime record read/write 0건, prepare-only brief만 반환,
사용량 확인 주장 없음. Automatic intent: SHA-256 account digest, current host
session·process, active role ID와 installed `usage_stop_remaining_percent`의 exact binding.
Optional threshold 인수는 installed 값과 일치할 때만 허용.

Automatic dispatch boundary:

1. `hive usage check`: current session의 사용량 preflight
2. `hive run resume --dispatch-intent automatic`: exact run revision·role·brief 하나에
   one-time authorization 하나 발급
3. Host: exact brief의 실제 실행과 authorization ID 단일 소비

Session window 우선, session 부재 시 exact single weekly fallback. History 위치:
`.hive/runtime/usage-history/<account-digest>.json`. Measurement/reset 역행, 동일 reset의
remaining 증가, malformed·tampered·symlink history: `usage_unknown` fail-closed.

Authorization 위치:
`.hive/runtime/dispatch-authorizations/<authorization-id>.json`. 동일 binding 재발급:
`already_issued`, exit `3`, brief 0개. Limited·unknown·expired permit: exit `3`, brief 0개.

Issued claim의 범위: Hive command의 같은 결과 재발급 차단. 이미 capture된 JSON의 Hive
외부 replay에 대한 cryptographic 방어는 범위 밖. Host dispatch boundary의 authorization
ID 단일 소비 필수.

## Prepare-only host dispatch

Hive의 host process·model·subagent 실행 0건. Brief와 authorization은 실행 명령이 아닌 exact
host-owned dispatch data.

## Hive-native orchestration 전환

현재 prepare-only 계약 위의 default-off 확장 계획:

- Immutable event revision + `EVENT-CURRENT.toml` 단일 commit
- Exact target·expected head·control epoch·authenticated one-time authority
- Typed claim·launch·heartbeat·lookup·non-launch·cancel·result receipt
- `dispatch-uncertain`과 proof-gated safe reclaim
- Logical scheduler·lease fencing·budget·backpressure
- Team mailbox·barrier·shared-path lease와 multi-goal aggregation
- Cancel·status·recover·usage monitor의 selected pointer·scheduler lock 독립 접근

정본 계획: [`../archive/plans/foundations/native-iterative-execution.md`](../archive/plans/foundations/native-iterative-execution.md).
Protocol: [`../archive/plans/foundations/contracts/06-native-orchestration-state.md`](../archive/plans/foundations/contracts/06-native-orchestration-state.md),
[`../archive/plans/foundations/contracts/07-native-orchestration-workflows.md`](../archive/plans/foundations/contracts/07-native-orchestration-workflows.md).

## Legacy external provenance

기존 pinned OMX/OMC owner의 foreign bytes·owner metadata: read-only provenance.
신규 workflow의 OMX/OMC 선택·command·runtime dependency 없음. Explicit migration은
별도 native run identity·staged generation·receipt·rollback locator 사용, 원본 변경 `0건`.

## 검증 계약

- 모든 action과 실패: `schemas/action-result.schema.json`
- Role, handoff, checkpoint, status, capability, dispatch brief와 loop request:
  Draft 2020-12 schema·format validation
- Source root·traversal·symlink·directory·FIFO·unreadable·oversized input의 bounded 거부
- Project와 fake HOME의 `.omx/.omc` foreign sentinel 불변
- Fresh-session recovery: transcript·SQLite 없이 tracked canonical artifact만 사용
- Automatic resume write 범위: Git-ignored Hive-owned usage history와 dispatch authorization
- Loop prepare write 범위: exact graph prepared record 하나; spawn·continuation 0건
- Ambient·selected pointer authority `0건`
- Provider API·credential·direct model/subagent process spawn `0건`
- Native scheduler activation 전 feasibility·ADR acceptance 필수
