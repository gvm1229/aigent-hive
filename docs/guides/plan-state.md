# 계획 상태 검사와 생성

## 정본

- `docs/state/PLAN.md`: 목표 버전과 `Active fragments` 표의 등록 문서만 현재 범위
- 상세 계획: 항목 ID·상태·의존성·완료 근거의 유일한 소유 위치
- 과거 완료 문서·보관 자료·미등록 파일: 현재 집계와 출시 허가에서 제외
- 파서: `scripts/plan_state.py`, 검사·생성 명령: `scripts/check-plan-state.py`, 시작 가능한 항목 계산: `scripts/plan-ready.py`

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

## 검사와 생성

```sh
python scripts/check-plan-state.py
python scripts/check-plan-state.py --write
```

- 기본 검사: 파일 변경 없음, 잘못된 상태·오래된 생성 결과에 실패 종료
- `--write`: `PLAN.md`·`CURRENT.md`의 `HIVE:PLAN-STATE` 생성 구간만 갱신
- 같은 입력의 두 번째 생성은 변경 0건. 생성 구간 밖 바이트·줄바꿈 보존
- 모든 입력·출력을 검증한 뒤 파일별 교체, 도중 변경은 거부. 여러 파일의 단일 원자성 주장 제외
- 부분 적용 오류는 실패로 보고, 재실행으로 정합화. 별도 영구 상태 파일 생성 없음
- 심볼릭 링크·경로 탈출·누락 파일·8KiB 이상 계획 문서 거부

## 지금 시작할 수 있는 항목

```sh
python scripts/plan-ready.py
python scripts/plan-ready.py --output json
```

| 묶음(JSON 이름) | 들어가는 항목 |
| --- | --- |
| 지금 시작 가능(`ready`) | `agent-owned`·`reopened`이고 `depends`가 모두 완료 |
| 다른 항목 대기(`waiting_items`) | `depends`에 미완료 항목 존재. 기다리는 ID와 상태 표시 |
| 외부 확인 대기(`waiting_evidence`) | `awaiting-external-evidence`·`blocked`. `reason` 표시 |
| 사용자 몫(`user`) | `awaiting-user-authority`. `reason` 표시 |
| 작업자 자리 기록에 이미 있음(`in_ledger`) | `hive session slot status`에서 실행 중이거나 끝난 작업. 새로 시작 금지 |

- 파일 변경 없음. 작업자가 끝났는데 계획이 `agent-owned`인 항목은 상태 줄 갱신 대상
- 실패·취소로 끝난 작업은 시작 가능에 남고 이유에 직전 결과 표시
- 자리 기록을 읽지 못하면 계획만으로 계산하고 첫머리에 주의 표시, JSON은 `ledger.status: unavailable`. `--no-ledger`는 일부러 읽지 않는 선택
- 종료 번호: 결과 출력 0(시작 가능 0개 포함), 잘못된 계획 1, 잘못된 인수 2
- 한계: 파일 겹침, 디스크·사용량 여유, 승인 필요 여부는 미판정. 지휘 세션이 별도로 확인

## 출시 연결

- `check-test-release-gate.py`도 같은 파서 사용, 별도 폴더 전체 검색으로 완료 항목 수집 금지
- 요청 제품 버전은 활성 계획과 동일, 계획·근거의 내용은 해당 후보 커밋에 포함 필수
- 소스 도구·출시 절차 완료, 과거 계획의 체크 표시, 미커밋 완료 변경으로 제품 공개 시험 허가 금지
- 번호 시험판의 기존 제품 변경·버전·이력 검사 유지, 안정판 승인의 대체 근거로 사용 금지
