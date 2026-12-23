# 후속 목록(backlog) 정비 계획

> 작성일: 2026-12-23
> 구분: 문서 정비(0.17.0 완료 기준 밖, `PLAN.md` Active fragments 미등록)
> 상태: BLR-001–004 구현, PR 검토 대기
> 기준: `develop` 35ab75ebd

## 쉬운 요약

후속 목록은 "지금은 안 하지만 나중에 할 일"을 모으는 곳. 지금 목록은 끝난 일과 남은 일이 섞이고, 최근에 미룬 일은 빠진 상태. 끝난 문서는 보관하고, 살아 있는 일만 한 표에 모으고, 다시 낡지 않게 확인 시점을 정하는 계획.

## 문제와 근거

- `backlog/`의 문서 16개(README 제외) 중 8개는 완료·폐기·승격된 항목
- 16개 중 대부분의 검토일이 2026-11-10에 정지. 이후 0.14.1–0.17.0의 완료 결과 미반영
- 첫 대기 항목이 0.12.0 이관분. `0.11.2 편입` 절은 이미 보관된 계획의 안내
- 0.17.0 뒤로 미룬 일은 조사 문서와 `docs/plans/` 바로 아래에 분산
- `docs/00-home.md`, `docs/01-index.md`, 지침은 여전히 `backlog/`를 정본으로 안내

## 결정

- 위치(유지관리자 2026-12-23): 유일한 후속 목록은 `docs/state/BACKLOG.md`. `HANDOFF.md`와 같은 폴더, 파일 이름은 대문자. 이유: 상태·계획·인계·후속 목록을 한 폴더에서 관리하고 프로젝트 상태를 한눈에 확인
- 같은 이유로 `docs/plans/PLAN.md`를 `docs/state/PLAN.md`로 이동. 결과: `docs/state/`에 `CURRENT.md`(상태)·`PLAN.md`(계획)·`HANDOFF.md`(인계)·`BACKLOG.md`(후속 목록). 활성 계획 조각은 `docs/plans/active/`에 유지
- `docs/plans/backlog/README.md`는 `BACKLOG.md`로 대체하고 제거. `docs/plans/backlog/`에는 목록이 연결하는 상세 문서만 유지
- 목록과 상세 계획 분리: 표에는 한 줄만, 상세는 연결된 문서. `docs/plans/` 바로 아래의 상세 계획은 이동 없이 연결
- `docs/plans/README.md`에는 후속 목록 연결만 유지. 개별 후속 작업의 중복 줄 제거
- 완료·폐기 문서는 삭제 대신 `docs/archive/plans/backlog/`로 이동, `MANIFEST.md`에 이전 경로·지문·대체 정본 기록
- 과거 증거 불변: `tests/results/legacy/`의 영수증과 이미 보관된 문서는 수정 제외
- 버전 번호 임의 배정 금지. 제품 동작 변경 0건. 계획 검사 스크립트의 경로 수정만 포함

## 항목별 처리

### 보관 8개

| 문서 | 이유 | 대체 정본 |
| --- | --- | --- |
| `alternative-indexes.md` | 완료·종료 | `docs/archive/plans/hybrid-vector-search-0.10.0.md` |
| `notion-wiki-backend.md` | 폐기 | `docs/decisions/ADR-0025-0.11.2-scope.md` |
| `obsidian-integration.md` | 별도 플러그인 후보 종료 | `docs/research/followup-feasibility-0.11.2.md` |
| `graphify-knowledge-graph.md` | 0.11.2 편입. 남은 일은 GPH112-003 | `docs/archive/plans/knowledge-graph-0.11.2.md` |
| `host-work-delegation.md` | 0.11.2 편입. 남은 일은 HCT112-004 | `docs/archive/plans/host-control-0.11.2.md` |
| `periodic-usage-interruption.md` | 0.11.2 편입. 남은 일은 HCT112-002·003 | `docs/archive/plans/host-control-0.11.2.md` |
| `knowledge-attachment-consistency.md` | 0.14.1에서 구현 | `docs/research/overhaul/OV141-004.md` |
| `usage-threshold-provenance.md` | 0.14.1에서 구현 | `docs/research/overhaul/OV141-002.md` |

### 유지하며 갱신 6개

| 문서 | 고칠 내용 |
| --- | --- |
| `0.12.0-deferred-host-acceptance.md` | 9개 ID 보존. 0.17.0 사용량 감시, orchestrator, 실제 Mac 사용으로 바뀐 전제를 항목별 대조 |
| `claude-host-acceptance.md` | "Claude 환경 부재" 제거. 종료된 OVX-005–007 대신 0.17.0 실제 실행 근거 연결, 증명 안 된 범위만 유지 |
| `platform-signing.md` | 외부 인증서 대기 유지, 검토일 갱신 |
| `deferred-os-checks.md` | 현재 규칙과 일치. 끝난 줄만 제거 |
| `project-local-global-readonly.md` | 구현 흔적은 간단한 검색에서 미발견. 현재 코드 기준 재확인 뒤 버전 미정 후보로 유지 |
| `website-separate-repo.md` | 새 저장소는 존재, 이 저장소의 `website/`도 존재. 남은 삭제·출시 확인 단계 갱신 |

### 확인 뒤 결정 3개

| 대상 | 확인 | 판정 |
| --- | --- | --- |
| `monitor-upgrade-recovery.md` | OV141-006의 실패가 이후 갱신과 OV170-230에서 재발했는지 검색 | 재발·미복구 근거가 있으면 유지, 재발 없고 복구 경로 시험이 있으면 보관 |
| `steering-0.12.1.md` | 현재 제품 지침에 추가 지시 보존과 충돌 질문이 있는지 대조 | 두 행동 모두 있으면 보관, 하나라도 없으면 없는 행동만 후보로 유지 |
| 데스크톱 앱 화면 | 유지관리자 장기 선호, 별도 문서 없음 | 목록에 유지, 가능성 조사 연결 |

### 새로 등록할 후보

아래는 문서에 남은 후보. 등록 전 현재 코드에서 미해결인지 항목별 확인, 해결된 항목 제외.

| 후보 | 출처 |
| --- | --- |
| Hive 지속 모드 | [계획](persistent-mode.md) |
| 코드베이스 재작성. 시작 순서는 유지관리자 결정 대기 | [계획](active/solid-rewrite.md) |
| 새 버전 설정 파일의 읽기 전용 보존과 설정 v1·v2 이전 정리 | [OV170-090](../research/overhaul/OV170-090.md) |
| 갱신 견본 시험으로 출시 관문 전환과 25개 버전 행렬 종료 | [OV170-090](../research/overhaul/OV170-090.md) |
| judge·수신 상자 확인증 검증기 통합 | [OV170-042](../research/overhaul/OV170-042.md) |
| 동결 판 자료의 코드 분리. 재작성 계획과 중복이면 합침 | [단계 7 검토](../research/overhaul/stage-7-review.md) |
| 자율 루프 작은 후속 5건 | [OV170-045](../research/overhaul/OV170-045.md) |
| `StopFailure` 기록과 `authorize` 허가증 경로 제거 | [사용량 auto](active/0.17.0-usage-auto.md) |
| 호스트 지침 파일의 길이·중복과 체크아웃 최신성 알림 | [OV170-076](../research/overhaul/OV170-076.md) |
| 세션 잠금 소유자 확인 강화 | [0.16.1 검토](../research/overhaul/OV161-review.md) |
| `knowledge_lock`의 Windows 간헐 실패 | [OV142-005](../research/overhaul/OV142-005.md) |

## BLR-001 결과(2026-12-23)

- 보관 8개: 모두 확정. `graphify-knowledge-graph`·`host-work-delegation`·`periodic-usage-interruption`의 남은 일은 `0.12.0-deferred-host-acceptance.md`가 정본이므로 대체 정본을 그 파일로 정정
- 유지 6개: 모두 유지. `deferred-os-checks.md`에는 제거할 끝난 줄 없음
- `steering-0.12.1.md`: 두 행동 모두 제품 지침에 부재, 후보로 유지
- `monitor-upgrade-recovery.md`: 다른 원인으로 재발 뒤 갱신 성공. 실제 작업 스케줄러 복구 확인 한 건으로 축소, `조사 필요`
- 새 후보: 자율 루프 5건 중 CRLF 비교는 OV170-081에서 해결되어 제외. 나머지 네 건은 따로 등록. 동결 판 자료 분리는 재작성 줄에 합침. `knowledge_lock`은 이후 수정이 있어 `조사 필요`
- 추가 등록: Discord 알림 언어, 고정 규칙 알림의 차단 전환, 0.16.1 소유자 제안, 작업 폴더 안 위치
- CI 계획 3개: 병합과 완료 조건 확인 뒤 보관. `main` 병합 뒤에만 확인할 수 있는 두 동작은 한 줄로 등록
- 한계: 코드와 문서 읽기로 판정, 제품 동작 재현 없음

## 새 목록 형식

`docs/state/BACKLOG.md`의 구성: 검토일, 사용 규칙 세 줄, 아래 표 하나, 보관 안내 한 줄.

| 칸 | 규칙 |
| --- | --- |
| 할 일 | 쉬운 말 한 줄과 상세 문서 연결 |
| 종류 | `기능`·`결함`·`정리`·`외부 확인` 중 하나 |
| 상태 | `시작 가능`·`결정 대기`·`외부 대기`·`조사 필요` 중 하나 |
| 다시 볼 조건 | 버전, 날짜 또는 관찰 가능한 사건 |
| 마지막 확인 | 실제로 내용을 대조한 날짜 |

- 정렬: `시작 가능`, `결정 대기`, `조사 필요`, `외부 대기`
- 완료·폐기 항목 금지. 활성 계획으로 옮긴 항목은 같은 변경에서 목록 제거
- 우선순위와 완료율 집계 없음

## 단계

### BLR-001 상태 대조

- 담당: Agent. 변경: 이 계획의 항목별 처리 표만
- 방법: 유지·확인·새 후보마다 코드, 시험, 최신 증거를 확인하고 `등록`·`보관`·`제외`와 근거 경로 기록
- 완료: 미판정 0건. 근거가 충돌하거나 부족하면 `조사 필요`로 등록, 완료 추정 금지

### BLR-002 보관과 연결 수정

- 선행: BLR-001
- 이동 전 각 파일의 SHA-256을 `docs/archive/MANIFEST.md`에 기록한 뒤 `git mv`
- 옮긴 문서 안의 상대 연결은 원본 바이트 보존을 위해 수정 제외. 보관 문서는 연결 검사 대상 아님
- `git grep -lF <파일명>`으로 찾은 현재 문서의 연결을 보관 경로나 대체 정본으로 교체
- 사실 문서: `graphify-0-10-adoption`, `usage-threshold-provenance`, `knowledge-storage`, `host-external-integrations`와 조건에 따라 `steering-preservation`의 한국어·영어 쌍 확인
- 원본 경로 수정 뒤 `python scripts/repin-fact-sources.py`로 지문 갱신
- 완료: 현재 문서의 옛 경로 참조 0건. 보관 문서와 `tests/results/legacy/`는 제외

### BLR-003 새 목록 작성

- 선행: BLR-002
- 변경: `docs/state/BACKLOG.md` 작성과 `docs/plans/backlog/README.md` 제거, 유지 문서 갱신, `docs/plans/README.md`의 중복 줄 정리, `docs/00-home.md`와 `docs/01-index.md`의 연결 확인
- 끝난 CI 계획 3개(`ci-fast-prepush-check.md`, `ci-speed-up.md`, `ci-update-matrix-nightly.md`)는 병합 PR과 완료 조건 대조 뒤 `docs/archive/plans/`로 이동. 미완료 조건은 목록에 등록
- `PLAN.md` 이동: `scripts/plan_state.py`, 관련 시험, `AGENTS.md`, 지침, `docs/00-home.md`, `docs/01-index.md`, `docs/guides/plan-state.md`, `CURRENT.md`, `HANDOFF.md`의 경로와 `PLAN.md` 안의 상대 연결 수정. 제품의 `.hive/runs/<run>/PLAN.md`는 다른 파일이므로 변경 제외
- `docs/state/README.md`: 네 파일의 역할을 한 줄씩 안내
- 완료: 모든 항목에 다섯 칸 값과 유효한 출처 존재, 현재 문서와 스크립트의 옛 `docs/plans/PLAN.md` 경로 0건

### BLR-004 다시 낡지 않게 하는 규칙

- 선행: BLR-003
- 변경: `.agents/directives/references/plan-reconciliation.md`의 기존 출시 뒤 보관 규칙에 두 문장 추가, `.agents/directives/04-documentation-state.md`에 네 상태 문서의 위치 기록
  - 정식판마다 후속 목록 전체 대조와 완료 항목 보관
  - 작업을 뒤로 미루는 변경은 같은 PR에서 후속 목록에 한 줄 등록
- 작업자 PR은 후보를 PR 본문에 적고, 공유 문서를 맡은 조정자가 등록. 기존 병렬 작업 규칙 유지
- 자동 날짜 검사기 추가 없음. 이유: 날짜만 바꾸는 형식적 갱신 방지와 최소 변경
- 완료: `python scripts/check-agent-directives.py` 통과

## 검증과 순서

BLR-001 → 002 → 003 → 004. PR 1개, 되돌리기는 그 PR의 되돌림 커밋.

```bash
python scripts/check-plan-state.py
python scripts/check-markdown-links.py
python scripts/check-human-documentation-style.py --all --output json
python scripts/check-agent-directives.py
python scripts/test-lanes.py --lane documentation
python scripts/dev-check.py quick
```

- 추가 확인: Source Wiki 색인 재생성 뒤 검사, 보관 파일 지문 일치, `git diff --check`
- 증명 범위: 문서 구조와 연결. 외부 대기 항목의 실제 호스트 동작 증명 아님
- 계획 검사 스크립트가 바뀌므로 문서 전용 병합 규칙 대신 PR CI 통과 뒤 병합
- 병합은 시험판 27번 게시 뒤. 착수 직전 최신 `develop` 재확인. 같은 공유 문서를 고치는 PR이 있으면 그 병합 뒤 진행

## 남은 결정

없음. 코드베이스 재작성의 시작 순서는 기존 별도 질문이며 이 정비의 선행 조건 아님.
