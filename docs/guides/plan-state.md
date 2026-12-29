# 계획 상태 검사와 생성

## 정본

- `docs/state/PLAN.md`: 목표 버전과 `Active fragments` 표의 등록 문서만 현재 범위
- 상세 계획: 항목 ID·상태·의존성·완료 근거의 유일한 소유 위치
- 과거 완료 문서·보관 자료·미등록 파일: 현재 집계와 출시 허가에서 제외
- 파서: `scripts/plan_state.py`, 검사·집계 명령: `scripts/check-plan-state.py`, 시작 가능한 항목 계산: `hive run open-work`

## 상세 계획 형식

```markdown
> Plan version: 0.11.0
> Scope: product
> Host Claude: supported; evidence: [확인 기록](../../research/example.md)
> Host Codex: unverified; reason: 실제 세션 미실행; fallback: 명령줄 직접 실행
> Host Antigravity: unsupported; reason: 해당 훅 없음; fallback: 수동 실행 안내

- [ ] [EXAMPLE-001] 구현 기준
  - state: agent-owned
```

- `Plan version`: 상위 계획의 `Product version`과 동일
- `Scope`: `product`, `source`, `release`. 공개 시험의 구현 근거는 `product` 완료 항목만 허용
- `Host Claude`·`Host Codex`·`Host Antigravity`: 계획에 필요한 기능의 호스트별 지원 상태. `product` 조각에 세 줄 모두 필수
  - `supported`: 근거 링크가 든 `evidence` 필수. 한 호스트의 목록·문서는 그 호스트의 근거로만 사용
  - `unverified`·`unsupported`: 이유 `reason`과 대안 `fallback` 필수
  - 예외: 규칙 도입(2026-12-24) 전에 등록된 조각 15개(`scripts/plan_state.py`의 `HOSTLESS_FRAGMENTS`). 목록 추가 금지, 상태를 적으면 똑같이 검사
  - 한계: 형식과 링크 유무만 검사. 근거의 사실 여부와 충분성은 검토자 책임
- ID: 대문자로 시작하는 영문·숫자 접두사와 하이픈·숫자 세 자리
- 체크박스 바로 아래 메타데이터 한 줄 필수, 필드 구분은 `; `
- 필수 필드: `state`. 선택 필드: `depends`, `completes-after`, `evidence`, `owner`, `reason`
- `depends`: 시작하기 전에 완료되어야 하는 항목 ID. `completes-after`: 시작에는 필요 없고 완료 표시 전에만 필요한 항목 ID
  - 쉼표로 구분. 두 필드를 합쳐 순환·자기 참조·누락·중복 거부
  - 예: 코드는 병합됐고 앞 항목의 24시간 측정만 남은 경우 `state: agent-owned; depends: EXAMPLE-001; completes-after: EXAMPLE-002`
  - `completes-after`가 없는 이전 줄은 그대로 유효
- `complete`: 체크 표시와 내용 지문이 결합된 Markdown 근거 필수, `depends`와 `completes-after`의 항목도 완료 상태
- 대기·차단: `awaiting-user-authority`, `awaiting-external-evidence`, `blocked`; 담당 `owner`와 구체적인 `reason` 필수
- 근거 형식: `repo:<저장소 상대 Markdown 경로>#sha256:<내용 지문>`
- PR 병합 뒤 실제 확인만 남은 항목: 지휘 세션이 `awaiting-external-evidence`로 변경하고 `reason`에 남은 확인을 한 줄로 기록. 병합된 코드만 필요한 다른 항목에서는 그 ID를 `depends`에서 `completes-after`로 이동
- 시험 기록은 `status: passed`와 `exit_code: 0` 확인. 근거의 의미와 충분성은 별도 검토 책임

## 검사와 집계

```sh
python scripts/check-plan-state.py
python scripts/check-plan-state.py --summary
```

- 두 명령 모두 파일 변경 없음. 잘못된 상태에는 실패 종료
- `--summary`: 범위별 완료·미완료와 열린 항목을 Markdown으로 출력. `develop` push마다 CI 실행의 요약 화면에도 표시
- 집계의 파일 저장 금지(OV170-297). `PLAN.md`·`CURRENT.md`에 `HIVE:PLAN-STATE` 구간이 다시 생기면 검사 실패. 이유: 저장한 숫자는 서로 무관한 PR끼리 충돌하는 원인
- 심볼릭 링크·경로 탈출·누락 파일·8KiB 이상 계획 문서 거부

## 지금 시작할 수 있는 항목

```sh
hive run open-work --plan docs/plans/active --record .agents/work/orchestrator/open-work.md
```

- 열린 항목은 모두 시작 가능. 기록에 Hive가 확인할 수 있는 조건(다른 항목, PR, 태그, 작업자, 질문, 시각)을 적은 항목만 대기
- 시작 가능한 항목이나 물을 것이 있으면 종료 5, 없으면 0. 0이 아니면 휴식과 "준비된 일 0" 보고 금지
- 기록 문법: orchestrator Skill의 [작업자 세션](../../.agents/skills/orchestrator/references/worker-sessions.md#open-work-record)과 `hive run open-work --help`
- 이 명령이 없는 39번 이하에서는 `cargo run -q -p hive-cli --bin hive -- run open-work …`로 소스에서 실행
- `depends`, `completes-after`, 상태 줄은 사람이 읽는 계획의 순서. 명령은 기록의 조건만 확인
- 한계: 파일 겹침, 디스크·사용량 여유, 승인 필요 여부는 미판정. 지휘 세션이 별도로 확인

## 출시 연결

- `check-test-release-gate.py`도 같은 파서 사용, 별도 폴더 전체 검색으로 완료 항목 수집 금지
- 요청 제품 버전은 활성 계획과 동일, 계획·근거의 내용은 해당 후보 커밋에 포함 필수
- 소스 도구·출시 절차 완료, 과거 계획의 체크 표시, 미커밋 완료 변경으로 제품 공개 시험 허가 금지
- 번호 시험판의 기존 제품 변경·버전·이력 검사 유지, 안정판 승인의 대체 근거로 사용 금지
