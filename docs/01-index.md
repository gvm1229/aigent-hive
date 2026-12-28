# Aigent Hive 전체 문서 색인

<!-- AIGENT-HIVE:PUBLIC-STABLE version=0.16.1 release-date=2026-11-26 -->

[문서 홈](00-home.md)에서 목적별 탐색 가능. 이 문서는 tracked `docs/` Markdown의
current catalog.

## Overview·README

| 문서 | 설명 |
| --- | --- |
| [Overview 안내](overview/README.md) | 제품 설명 영역 MOC |
| [제품 개요](overview/product.md) | 목적·지원 범위·원칙·기능 |
| [스킬 모음](skills.md) | Source·product Skill 이름·기능·사용 예시 |
| [컴퓨터 간 지식 이전](guides/knowledge-transfer.md) | 개발 중인 이전 명령·충돌 검토·선택형 벡터 재생성 |
| [English README](../README.md) | 간결한 English 입구 |
| [한국어 README](readme/README.ko.md) | 간결한 한국어 입구 |
| [License](licensing.md) | Apache-2.0 적용 범위 |
| [Guidance schema](guidance-schema.md) | Consumer shared marker contract |
| [사용자 경험 개선 후보](research/hive-user-experience-tips-2026-09-26.md) | 별도 조사 작업의 소스 비교·후속 후보 |
| [프로젝트 지식과 전역 읽기 전용](research/project-local-global-readonly-0.14.0/README.md) | 공개0.14.0 기능 표·재현·소스 근거·수정 후보 계획 |
| [임계값 변경 확인 기록 오류](research/usage-threshold-provenance-0.14.0/README.md) | 미완료 기록과 독립인0.14.0 결함 재현·0.14.1 수정 후보 |
| [0.11.0 출시 준비](plans/0.11.0-stable-readiness.md) | 수정 검증·다음 공개 시험·최종 준비 판정 |

## Architecture

| 문서 | 설명 |
| --- | --- |
| [Architecture 안내](architecture/README.md) | Architecture MOC |
| [Source layout](architecture/source-layout.md) | Source·release·consumer tree와 crate |
| [한국어 언어 core](architecture/korean-language-core.md) | 자동 한국어 검사·윤문·pack lifecycle |
| [선택형 벡터 검색](architecture/vector-search.md) | 동의·권한·파생 색인·중단 재개 계약 |
| [벡터 검색 시각 설명](hive-vector-search.ko.html) | 생성·검색 흐름·기술 구성·실측·사용 안내 |
| [벡터 성능 수용 결정](research/vector-acceptance-2026-08-29.md) | 스트레스 기준 조정·안내·시각 문서 계획 |
| [Agent 지침 ownership](architecture/agent-directive-ownership.md) | Source·소비자 directive 단일 정본·크기 기준 |
| [Role lifecycle](architecture/role-lifecycle.md) | Persistent role·handoff |
| [Run lifecycle](architecture/run-lifecycle.md) | Checkpoint·event·scheduler·receipt·cancel·resume |
| [Skill consent](architecture/skill-consent.md) | Optional Skill approval |
| [Hook consent](architecture/hook-consent.md) | Fallback hook approval |
| [Judge trust](architecture/judge-trust-boundary.md) | Clean-context Ed25519 quorum |
| [믿고 맡기기](architecture/trusted-workflow.md) | 앱이 바뀌어도 지킬 작업 방식의 약속·확인·앱별 부품 |
| [업그레이드 계약](architecture/upgrade-contract.md) | 어떤 옛 버전에서도 갱신 한 번(U1–U9) |
| [Release·update trust](architecture/release-update-trust-boundary.md) | Attestation·local integrity·migration·recovery |

## Decisions

| 문서 | 설명 |
| --- | --- |
| [Decision 안내](decisions/README.md) | ADR MOC |
| [Product release decisions](decisions/product-release-decisions.md) | Current product decision summary |
| [ADR-0001](decisions/ADR-0001-source-release-installed-boundary.md) | Source·release·installed 분리 |
| [ADR-0002](decisions/ADR-0002-subscription-host-only.md) | Subscription host-only |
| [ADR-0003](decisions/ADR-0003-markdown-sqlite-boundary.md) | Markdown 정본·SQLite projection |
| [ADR-0004](decisions/ADR-0004-orchestration-ownership.md) | Orchestration ownership |
| [ADR-0005](decisions/ADR-0005-license-boundary.md) | License boundary |
| [ADR-0006](decisions/ADR-0006-version-lifecycle.md) | Version lifecycle |
| [ADR-0007](decisions/ADR-0007-ed25519-judge-trust.md) | Judge trust |
| [ADR-0008](decisions/ADR-0008-release-integrity.md) | Release 출처·local 무결성 |
| [ADR-0009](decisions/ADR-0009-user-plugin-project-knowledge-boundary.md) | User·project knowledge |
| [ADR-0010](decisions/ADR-0010-native-first-usage-sensors.md) | Native-first usage sensor |
| [ADR-0011](decisions/ADR-0011-source-wiki-independence.md) | Source Wiki independence |
| [ADR-0012](decisions/ADR-0012-global-onboarding-shared-index.md) | Global onboarding·shared index |
| [ADR-0013](decisions/ADR-0013-0.8-release-scope.md) | `0.8.0` test distribution |
| [ADR-0014](decisions/ADR-0014-docs-wiki-architecture.md) | `docs/` Wiki architecture |
| [ADR-0015](decisions/ADR-0015-host-native-skill-composition.md) | v0.9 host-native Skill 조합 |
| [ADR-0016](decisions/ADR-0016-global-knowledge-rag.md) | v0.9 전역 knowledge RAG |
| [ADR-0017](decisions/ADR-0017-0.9-full-release.md) | `0.9.0` 정식 릴리스 |
| [ADR-0018](decisions/ADR-0018-notion-wiki-backend.md) | Notion Wiki backend |
| [ADR-0019](decisions/ADR-0019-hive-native-iterative-execution.md) | Hive-native 반복 실행 소유권 |
| [ADR-0020](decisions/ADR-0020-0.10.0-product-scope.md) | `0.10.0` 최종 제품 범위 |
| [ADR-0023](decisions/ADR-0023-foundation-refactor.md) | 기존 기능 유지·핵심 흐름 우선 리팩터링 |
| [호스트 메모리 끄기](decisions/host-memory-off.md) | 호스트 자체 메모리 끄기 권장과 이유(OV170-076 S19) |

## Guides

| 문서 | 설명 |
| --- | --- |
| [Guide 안내](guides/README.md) | Guide MOC |
| [믿고 맡기기 안내](guides/trusted-workflow.md) | 처음 보는 사용자용: 작업 방식·앱별 시작·기다림·Discord·분담 |
| [0.17.0 시험판 40 뒤 확인](guides/0.17.0-test40-checks.md) | 외부 증거를 기다리는 항목의 확인 순서와 담당 |
| [Development](guides/development.md) | Dependency·build·test |
| [Test lanes](guides/test-lanes.md) | Python 대장·실행 lane·fixture 경계 |
| [CI 구성과 속도](guides/ci-pipeline.md) | 변경 분류·병합 관문·캐시·실행기 미할당 재실행 |
| [선택형 의미 검색](guides/vector-search.md) | 질문별 검색 선택과 승인형 설치·복구 |
| [Branching](guides/branching-rules.md) | `develop`·`main` integration |
| [Commit](guides/commit-rules.md) | Task별 independent commit |
| [Installed usage monitor](guides/usage-monitor.md) | 설치본 단일 정책의 source 적용 |
| [Judge attestation](guides/ed25519-judge-attestations.md) | External signature ceremony |
| [Release·update](guides/release-update.md) | Update·candidate·publication procedure |
| [Code signing policy](guides/code-signing-policy.md) | 무료 platform signing 상태·privacy·검증 경계 |
| [npm Trusted Publisher](guides/npm-trusted-publisher.md) | six npm package OIDC 연결·test·stable publication |
| [출시 검증용 빌드](guides/release-verification-builds.md) | Developer test version의 목적·설치·수용 기준 |
| [공개 HTML 디자인 원칙](guides/public-html-design-principles.md) | Hive 안내 HTML의 브랜드·정보 구조·반응형·명령 정확성 기준 |

## Releases

| 문서 | 설명 |
| --- | --- |
| [`0.16.1`](releases/0.16.1.md) | 삭제·이동된 폴더·바뀐 결과·중단된 기록·잡파일·남은 잠금의 지식 작업 차단 수정 |
| [`0.16.0`](releases/0.16.0.md) | 갱신 자료 보존·자동 백업·사용량 표시·실험 단계 역할 간 메시지 |
| [`0.15.3`](releases/0.15.3.md) | 에이전트 주도 프로젝트 설정·여러 사실 기록·주제별 기억 회수 |
| [`0.15.2`](releases/0.15.2.md) | 여러 앱 동시 설치·Claude·Antigravity 설치 복구 |
| [`0.15.1`](releases/0.15.1.md) | 쉬운 명령 결과·로컬 프로젝트 감지·Hive 지식 기록 규칙 |
| [`0.15.0`](releases/0.15.0.md) | 하위 기능 입구 9개·역할 설정·비활성 작업 미리보기 |
| [`0.14.2`](releases/0.14.2.md) | 큰 감시 실행 파일 정리 복구 |
| [`0.14.1`](releases/0.14.1.md) | 임계값 기록·지식 연결 수정, 감시 실행 파일 정리, 저장 공간 보고 |
| [`0.14.0`](releases/0.14.0.md) | 모델 없는 터미널 설정·재개·자료 보존 제거 |
| [`0.13.2`](releases/0.13.2.md) | 정식 게시 보류·기능 호환 개발 기록 |
| [`0.13.1`](releases/0.13.1.md) | 조회 회복·보존 갱신 보정 |
| [`0.13.0`](releases/0.13.0.md) | 선택형 Windows Codex 실행 중단·알림 전용 창 |
| [Release 안내](releases/README.md) | 제품 버전별 출시 안내 MOC |
| [`0.11.1`](releases/0.11.1.md) | Codex 기본 스킬 중복 정리·Windows Claude 전역 설치 수정 |
| [`0.11.0`](releases/0.11.0.md) | 정식 출시: Hook 보호·긴 대화 지침 복구·프로젝트 갱신·사용량 리셋 중단 |
| [`0.8.0`](releases/0.8.0.md) | npm 시험 배포용 제품 후보 |
| [`0.9.0`](releases/0.9.0.md) | `0.8.0` 대비 변경점·정식 출시 gate |
| [`0.9.3`](releases/0.9.3.md) | 프로젝트 간 지식 접근·자동 공유 정식 출시 |
| [`0.9.4`](releases/0.9.4.md) | Skill 표시·전역 검증·지식 안내·프롬프트 기본값 정식 출시 |
| [`0.10.0`](releases/0.10.0.md) | 벡터 검색·지식 graph·컴퓨터 간 지식 이전·한국어 품질·검증형 작업 흐름 |
| [`0.10.1`](releases/0.10.1.md) | 일반 harness migration·사용량 기준 즉시 재평가 |
| [`0.10.3`](releases/0.10.3.md) | 전역 `hive update` 수렴·새 질문 대기와 자동 재개·지침 품질 개선 |

## 0.13.0 관련 문서

- [정식 출시 확인](research/stable-release-0.13.0.md)
- [공개 시험 수용](research/public-test-0.13.0.md)·[정식 출시 실행](plans/0.13.0-stable-release.md)
- [0.13.0 출시 검증](research/release-0.13.0.md)
- [0.13.0 출시 노트](releases/0.13.0.md)·[승인한 구독 안내](releases/0.13.0.subscriber.ko.md)
- [없앤 중단 기능의 결정](decisions/reset-stop-boundary.md)·[사용량 모니터 결정](decisions/ADR-0032-usage-monitor-only.md)
- [이전 0.11.1 출시 실행](plans/0.11.1-stable-release.md)

## Research

- [0.11.0 공개 HTML 안내 갱신](plans/0.11.0-public-html-refresh.md): 안정판 기능·설치 경로 동기화

- [리팩터링 측정 기준](research/refactor-baseline-0.11.0.md): 기존 CLI·지식 평가·지침 크기
- [호스트 연결 확인 범위](research/host-contract-matrix-0.11.0.md): 설치 버전·공식 규약·실제 실행의 구분
- [정책 규칙과 최종 검사 위치](architecture/policy-rule-inventory.md): `HK-001`, `RFP-001`의 범위와 한계

| 문서 | 설명 |
| --- | --- |
| [Research 안내](research/README.md) | Dated external research MOC |
| [프로젝트 전체 정책 검사](research/project-policy-enforcement-2026-09-18.md) | 규칙별 강제 지점·훅 한계·최소 재설계 |
| [호스트 정책 훅 조사](research/host-policy-hooks-2026-09-18.md) | 세 호스트 공식 계약·실제 강제 경계·0.11.0 설계 |
| [브랜치 이름 규칙 조사](research/branch-naming-audit-2026-09-18.md) | 금지 접두사 생성 원인·검사 누락·수정 제안 |
| [Codex app-server usage](research/codex-app-server-usage-sensor.md) | Codex native sensor |
| [Claude usage](research/claude-code-native-usage-sensor.md) | Claude status-line sensor |
| [Antigravity usage](research/antigravity-native-usage-sensor.md) | Antigravity native surface |
| [CodexBar usage](research/codexbar-usage-sensor.md) | Optional fallback sensor |
| [Codex Skill budget](research/codex-skill-context-budget.md) | Skill metadata·context cost |
| [Plugin host surface](research/user-plugin-host-surfaces.md) | 세 host install surface |
| [SQLite index](research/rusqlite-sqlite-index.md) | `rusqlite`·FTS5 evidence |
| [Knowledge 이식·scan](research/knowledge-portability-ingestion-retrieval.md) | Portable bundle·collection·retrieval evidence |
| [`AI_Learning` 적용 후보](research/ai-learning-hive-application-candidates-2026-08-21.md) | Graphify·Markdown 관계 graph·`0.10.0` 대비 권장 `0.10.0` 범위 |
| [AI_Learning 전용 일일 검토](research/ai-learning/README.md) | 기존 구현 계획과 분리한 조사·후보·일일 검토, [시각 설명 계획](research/ai-learning/proposals/2026-10-13-visual-plan.md) |
| [`0.10.0` 후보 검토](research/0.10-backlog-archive-candidate-review-2026-08-22.md) | Backlog 전체·Archive 미완료 checklist의 승격 가치 |
| [Vector·file memory 검토](research/vector-memory-0.10-feasibility-2026-08-22.md) | Anthropic file memory·Qdrant·SQLite hybrid search |
| [Vector 재검증 결과](research/vector-requalification-0.10-2026-08-24.md) | 50,000개 고유 embedding·증분·재개 hard gate 판정 |
| [한국어 언어 core 공개 시험 수용](research/korean-language-core-0.10-acceptance-2026-08-24.md) | 공개 npm 3개 운영체제·blind A/B·pack rollback 근거 |
| [v0.9 capability inventory](research/v0.9-omx-omc-capability-inventory.md) | OMX·OMC·Hive `adopt|merge|exclude` 근거표 |
| [Discord·Notion host integration](research/discord-notion-host-integrations.md) | Host plugin·MCP·outbound 알림 경계 |
| [Discord 서버 템플릿](research/discord-server-template-2026-12-26.md) | 템플릿의 복사 범위·봇 권한·재사용할 코드. [설계](plans/discord-server-template-design.md)·[0.17.1 계획](plans/backlog/0.17.1-discord-server-template.md) |

## Facts

| 문서 | 설명 |
| --- | --- |
| [Atomic fact 안내](facts/README.md) | Fact schema·pair·index contract |
| `facts/en/*.md` | English atomic fact |
| `facts/ko/*.md` | Korean exact pair |

Fact별 catalog는 migration 완료 뒤 이 section과 [Fact 안내](facts/README.md)에 추가.

## State

| 문서 | 설명 |
| --- | --- |
| [State 안내](state/README.md) | State MOC |
| [CURRENT](state/CURRENT.md) | Evidence-backed handoff·next action |
| [Marketing deck record](state/artifacts/aigent-hive-marketing-deck.md) | External artifact locator·resume |

## Archive

| 문서 | 설명 |
| --- | --- |
| [Archive 안내](archive/README.md) | 완료·대체 계획과 과거 상태 |
| [이전 명세](archive/MANIFEST.md) | 이전 경로·digest·대체 정본 |

## Plans

| 문서 | 설명 |
| --- | --- |
| [Plan 안내](plans/README.md) | Plan structure |
| [계획 상태 검사](guides/plan-state.md) | 단일 파서·집계 출력·출시 근거 연결 |
| [Active plan](state/PLAN.md) | Sole active plan entrypoint |
| [기반 구조 리팩터링](archive/plans/refactor-foundations.md) | 공통 기준·실행 순서·검증·되돌리기 |
| [작업 후 개선 후보 검토](archive/plans/hook-review-candidates-0.11.0.md) | 승인 제안의 후보·사람 검토·자동 수정 방지 |
| [지식·호스트 리팩터링](archive/plans/refactor-context-hosts.md) | 지식 이어 가기·Codex 우선 수용 |
| [안전·설치 리팩터링](archive/plans/refactor-policy-transactions.md) | 코드 검사·파일 변경 책임 분리 |
| [계획·상태 리팩터링](archive/plans/refactor-plan-state.md) | Markdown 정본 기반 집계 생성 |
| [Backlog](state/BACKLOG.md) | 버전 비종속 후보 |
| [References](plans/references.md) | Non-normative references |
| [`0.9.5` 출시 마감](archive/plans/releases/0.9.5/release-0.9.5-stable-publication.md) | Windows 공개 안정판 수용 완료 기록 |
| [문서 구조 정리](archive/plans/releases/0.10.0/documentation-structure-0.10.0.md) | Archive·Backlog·현재 정본 축소 완료 기록 |
| [시험 구조 재편](archive/plans/releases/0.10.0/test-organization-0.10.0.md) | 목적별 시험·fixture 완료 기록 |
| [Graphify 지식 graph](archive/plans/releases/0.10.0/graphify-knowledge-graph-0.10.0.md) | 조사·도입 중단 기록 |
| [작업 자동 분담 조사](archive/plans/releases/0.10.0/host-work-delegation-research-0.10.0.md) | 공식·실제 가능성 조사 완료 기록 |
| [`0.10.0` 관계 graph](archive/plans/knowledge-relationship-graph-0.10.0.md) | Markdown 관계·Graphify code-only adapter |
| [`0.10.0` vector search](archive/plans/hybrid-vector-search-0.10.0.md) | 조건부 hybrid vector 구현 gate |
| [`0.10.0` Skill 예약](archive/plans/host-owned-skill-reservations-0.10.0.md) | Host-owned Skill 세션 예약 |
| [`0.10.0` nested scan](archive/plans/nested-project-knowledge-scan-0.10.0.md) | 상위 Git 저장소 아래 등록 project scan |
| [`0.10.0` 출시](archive/plans/release-0.10.0.md) | 번호 시험판·안정판 |
| [`0.10.0` Judge](archive/plans/adversarial-judge-0.10.0.md) | 명시적 adversarial Judge |
| [`0.10.0` Agent 지침](archive/plans/agent-directive-optimization-0.10.0.md) | Source·소비자 지침 정리 |
| [`0.10.0` 시험 gate](archive/plans/automatic-test-release-gate-0.10.0.md) | 제품 변경 공개 시험 자동화 |
| [`0.10.0` 연속 실행](archive/plans/host-neutral-continuation-0.10.0.md) | Host-neutral closure·hook |
| [`0.10.0` Skill migration](archive/plans/skill-retirement-migration-0.10.0.md) | Rename·폐기 artifact 정리 |
| [Source devlog](archive/plans/source-draft-devlog.md) | Source-only 기술 글 초안 |
| [`0.9.5` 공개 문서](archive/plans/stable-public-documentation-0.9.5.md) | Stable-only 공개 안내 |
| [`0.10.0` vector onboarding](archive/plans/vector-onboarding-0.10.0.md) | 벡터 최초 설정 안내 |
| [연속 실행 hook 조사](research/host-neutral-continuation-hooks-0.10-feasibility-2026-08-22.md) | 세 host 가능성 검토 |
| [`0.10.1` harness·usage 수정](archive/plans/harness-upgrade-0.10.1.md) | 일반 migration·threshold recheck |
| [`0.10.1` 공개 시험](archive/plans/release-0.10.1.md) | `test.1` 공개 수용 |
| [0.11.1 스킬 제공·자동 정리](archive/plans/skill-delivery-0.11.1.md) | Codex 중복 제거·수정 보존 |
| [0.11.1 출시 기록](releases/0.11.1.md) | 호환 수정·시험 준비 |
| [0.11.1 자동 정리 검증](research/skill-delivery-0.11.1.md) | 실행 범위·예외·남은 수용 |
| [0.11.1 공개 시험 수용](research/skill-delivery-public-test-0.11.1.md) | 세 운영체제·공개 소스·설치 승인 인계 |
| [0.10.2 전역 갱신](archive/plans/global-user-update-0.10.2.md) | 이전 구현·검증 보존 |
| [0.10.2 지침 품질](archive/plans/instruction-quality-0.10.2.md) | 이전 개선·근거 보존 |
| [ADR-0022](decisions/ADR-0022-global-user-update.md) | 0.10.2 전역 갱신 결정 |
| [0.10.2 출시](archive/plans/release-0.10.2.md) | 이전 출시 검증 보존 |

## 0.12.0 범위와 이전 조사

- [후속 조사 절차](plans/0.11.2-scope-research.md)
- [구현 가능성 조사](research/followup-feasibility-0.11.2.md)
- [구현과 Windows 검증 범위](research/implementation-evidence-0.11.2.md)
- [`0.12.0`](releases/0.12.0.md)·[승인된 완료 기능 안내문](releases/0.12.0.subscriber.ko.md)·[이전 0.11.2 초안](releases/0.11.2.md)
- [0.12.0 검증](research/implementation-evidence-0.12.0.md)
- [Linux 격리 검증 순서](plans/linux-qualification-0.12.0.md)
- [승인 뒤 실제 호스트 검증](plans/host-acceptance-0.12.0.md)
- [시험판 출처와 안정판 호환성 분리](archive/plans/release-provenance-0.12.0.md)
- [0.12.0 정식 출시 실행](plans/0.12.0-stable-release.md)
- [0.12.0에서 이관한 미완료9개](plans/backlog/0.12.0-deferred-host-acceptance.md)
- [호스트 지원과 연결 검토](guides/host-support-0.11.2.md)
- [범위 결정](decisions/ADR-0025-0.11.2-scope.md)
- [호스트 사용량·중단·분담](archive/plans/host-control-0.11.2.md)
- [Graphify 잔여](archive/plans/knowledge-graph-0.11.2.md)
- [계측·진단·macOS 최종 수용](archive/plans/qualification-0.11.2.md)

- [0.11.2 사실 English](facts/en/v0-11-2-scope.md)·[한국어](facts/ko/v0-11-2-scope.md)

## 이전 출시의 완료 문서

- [0.11.0 정식 출시](plans/0.11.0-stable-release.md)·[게시 근거](research/0.11.0-stable-release-2026-09-27.md)
- [0.11.1 Claude 설치](archive/plans/claude-user-install-0.11.1.md)
- [0.11.1 지침·스킬 계획](archive/plans/directive-localization-and-project-skills-0.11.1.md)·[조사](research/directive-localization-and-project-skills-0.11.1.md)
- [0.11.1 출시 검증 보완](archive/plans/release-qualification-repairs-0.11.1.md)
- [0.11.1 스킬 결합 계획](archive/plans/skill-merge-0.11.1.md)·[조사](research/skill-merge-0.11.1.md)·[test.7 기록](research/skill-merge-public-test7-0.11.1.md)
- [0.11.1 시험 정리](archive/plans/test-cleanup-0.11.1.md)·[승인된 공지](releases/0.11.1.subscriber.ko.md)

- [0.12.0 정식 게시의 독립 확인](../tests/results/stable-release-0.12.0.md)
- [0.12.0 Discord 누락 공지 복구](plans/0.12.0-discord-recovery.md)
- [0.12.0 Discord 실제 전송 확인](../tests/results/discord-notification-0.12.0.md)
- [업데이트 안내문 종류별 섹션 형식](plans/update-summary-sections.md)
- [0.12.0 섹션 형식 안내문 미리보기](releases/0.12.0.subscriber.sectioned-preview.ko.md)
- [0.12.0 섹션 공지 실제 전송](../tests/results/discord-sectioned-notification-0.12.0.md)
- [0.12.0 명사형 안내문 수정 초안](releases/0.12.0.subscriber.concise-preview.ko.md)

## 0.13.1 사용량 모니터 보정

- [공개 시험 수용](research/public-test-0.13.1.md)·[정식 실행](plans/0.13.1-stable-release.md)
- [0.13.1 정식 공개 확인](research/stable-release-0.13.1.md)·[공개 파일 검증](../tests/results/release-0.13.1-stable.md)

- [갱신 보정 계획](archive/plans/usage-upgrade-0.13.1.md)·[반복 갱신 검증](research/usage-upgrade-repeat-0.13.1.md)
- [개발 설치 복구 계획](archive/plans/developer-install-recovery.md)·[추가 지시 보존 결정](decisions/steering-preservation.md)

## 0.13.2 기능 호환

- [출시 범위 검토본](releases/0.13.2.md)·[미발송 구독자 안내 초안](releases/0.13.2.subscriber.ko.md)
- [공개 시험 수용](research/public-test-0.13.2.md)
- [정식 게시·로컬 적용](plans/0.13.2-stable-release.md)

## 0.14.0 대화형 CLI

- [실제 모델 정확성·입력 비용·지속 회귀](research/cli-model-validation-0.14.0.md): 고정 사례와 비교 표본, 실패 보존·조건별 반복 제한

- [장기 정체 감사와 상세 인계](research/0.14.0-handoff-2026-10-26.md): 원래 완료 조건·확인한 구현·현재 결함·다음 수용

- [미게시 변경 안내 초안](releases/0.14.0.md): 확인한 범위와 남은 수용 조건

- [상세 구현 계획](plans/0.14.0-implementation.md)·[현재 결정](decisions/interactive-cli-0.14.0.md)·[조사 근거](research/interactive-cli-0.14.0.md)
- [전역 CLI의 로컬 검증](research/cli-local-validation-0.14.0.md): 설정 이전·실패 뒤 재개·증명 범위와 이전 근거
- [0.14.0 공개 시험 근거](research/public-test-0.14.0.md): 후보·게시·고정 지문·공개 파일 수용과 한계
- [갱신 연결의 Windows 검증](research/cli-update-validation-0.14.0.md): 공개0.13.1 원본의 첫 질문·적용, 콘솔 입력 수정, 새 명령의 무입력 결과
- [진행 기록의 대상과 쓰기 복구](research/cli-state-recovery-0.14.0.md): 같은 경로의 다른 폴더 구분, 중단된 기록 교체, 범위별 복구
- [설정 입력과 프로젝트 CLI 검증](research/cli-project-validation-0.14.0.md): 입력 출처·전역 변경 메뉴·콘솔 중단·새 프로젝트 설정
- [프로젝트 재설정과 역할 보존](research/cli-project-reconfiguration-0.14.0.md): 사용자 수정 병합·기존 답안 이전·역할 동의·중단 재개
- [전역 맞춤 설정과 범위 검사](research/cli-user-settings-0.14.0.md): 알림·배경 설명·프로젝트별 기준·등록 정보 조회와 남은 색인 범위
- [색인 범위와 종료 복구](research/cli-index-lifecycle-0.14.0.md): 게시 색인 보존·해제 원문 복원·잠금 재사용·실제 종료 재개
- [위키 재활성화와 색인 게시 복구](research/cli-index-reactivation-0.14.0.md): 외부 폴더 범위 동의·일반 파일 승인·여섯 종료 지점 재개
- [사용량 경고와 일반 설정의 감시 해제](research/cli-usage-settings-0.14.0.md): 기준별 경고 이력·종료 확인·해제 보존·분리한 예약 시험
- [CLI 기반 구현의 누적 상태 보존](archive/state/0.14.0-cli-foundations-2026-10-24.md): 과거 단계별 검사 횟수와 당시 증명 한계
- [첫 갱신의 콘솔 연결 조사](research/legacy-update-console-0.14.0.md): 공개0.13.1 원본·Windows 실제 경로 조회와 부모 식별 한계
- [첫 갱신 시험의 격리 실수와 복구](research/legacy-update-test-isolation-0.14.0.md): 잘못된 npm 대역·기존13.1 복구·시험 설치 경로 제한
- [이전0.13.2 계획](archive/plans/0.13.2-before-interactive-cli.md)·[이전 전체 상태](archive/state/0.13.2-before-interactive-cli.md)

## 보존 기록 색인

문서 홈에서 직접 연결되지 않던 보존 문서의 진입점.

### 재정비 근거

- [OVD-001·OVD-002 근거 — 기존 작업 분리와 커밋](research/overhaul/OVD-002.md)
- [OVD-003 근거 — develop push와 병합 완료 브랜치 정리](research/overhaul/OVD-003.md)
- [단계 0 사후 검토 — Fable 5.2 advisor](research/overhaul/stage0-review.md)
- [OVD-004 근거 — 미등록 활성 조각 보관](research/overhaul/OVD-004.md)
- [OVD-005 근거 — CURRENT.md 축소와 표기 수정](research/overhaul/OVD-005.md)
- [OVD-006 근거 — 사용량 지침 보완](research/overhaul/OVD-006.md)
- [OVD-007 근거 — AI 공동 작성자 표기 거부 검사](research/overhaul/OVD-007.md)
- [OVD-008 근거 — 백로그·개요 문서 갱신](research/overhaul/OVD-008.md)
- [OVD-009 근거 — 시험 기록 보존과 검색 제외](research/overhaul/OVD-009.md)
- [OVD-010 근거 — develop 병합과 단계 0 브랜치 종료](research/overhaul/OVD-010.md)
- [OV141-001 근거 — 0.14.1 시작과 계획 전환](research/overhaul/OV141-001.md)
- [OV141-002 근거 — 사용량 임계값 확인 기록 오류 수정](research/overhaul/OV141-002.md)
- [OV141-003 근거 — 공통 지식 연결 동작 결정](research/overhaul/OV141-003.md)
- [OV141-004 근거 — 공통 지식 연결 상태 수정](research/overhaul/OV141-004.md)
- [OV141-005 근거 — 감시 실행 파일 보관 2개 제한](research/overhaul/OV141-005.md)
- [OV141-006 근거 — 미완료 감시 갱신 복구(축소 범위)](research/overhaul/OV141-006.md)
- [OV141-007 근거 — 저장 용량 보고와 정리 미리보기](research/overhaul/OV141-007.md)
- [OV141-008 근거 — README·출시일·Claude Code 표시](research/overhaul/OV141-008.md)
- [OV141-009 근거 — 0.14.1 번호 공개 시험 수용](research/overhaul/OV141-009.md)
- [OV141-010 근거 — develop 병합과 단계 브랜치 종료](research/overhaul/OV141-010.md)
- [OV141-011 근거 — 정식 게시 완료와 PC 파일 수 검증 실패](research/overhaul/OV141-011.md)
- [단계 1 병합 전 검토 — Fable 5.2 advisor](research/overhaul/stage1-review.md)

### 점수 기반 개선 설계 초안

- [점수 기반 작업·하네스 개선 설계 결정](decisions/score-driven-improvement.md)
- [Score-Based Hive Improvement Direction](facts/en/harness-improvement-research.md)
- [점수 기반 Hive 개선 방향](facts/ko/harness-improvement-research.md)
- [01 — 점수·자료 계약과 증거 결합](plans/details/score-driven-improvement/01-contracts.md)
- [02 — 작업별 평가표와 평가 신뢰도](plans/details/score-driven-improvement/02-profiles.md)
- [03 — 두 반복의 제어·예산·소스 적용](plans/details/score-driven-improvement/03-workflow.md)
- [04 — 제한된 하네스 개선과 경험 재사용](plans/details/score-driven-improvement/04-harness.md)
- [05 — 경험 재사용·승격·복구](plans/details/score-driven-improvement/05-experience.md)
- [06 — 출하·호환·실제 수용](plans/details/score-driven-improvement/06-delivery.md)
- [07 — 실제 호스트·운영체제·공개 수용](plans/details/score-driven-improvement/07-qualification.md)
- [점수 기반 작업·하네스 개선 최종 구현 계획](plans/score-driven-improvement-0.14.0.md)
- [기존 점수 평가 논의와 분리한 추가 후보](research/ai-learning/score-evaluation-2026-10-23/additional-findings.md)
- [research/ai-learning/score-evaluation-2026-10-23/baseline-original.md](research/ai-learning/score-evaluation-2026-10-23/baseline-original.md)
- [Hive 작업별 점수 평가 제안](research/ai-learning/score-evaluation-2026-10-23/baseline.md)
- [Harness² 심층 조사와 Hive 비교](research/ai-learning/score-evaluation-2026-10-23/harness2-research.md)
- [점수 평가 제안 저장과 추가 자료 검토](research/ai-learning/score-evaluation-2026-10-23/review-plan.md)

### AI 학습 일일 검토

- [2026-10-21 AI_Learning 일일 검토](research/ai-learning/reviews/2026-10-21.md)
- [2026-10-22 AI_Learning 일일 검토](research/ai-learning/reviews/2026-10-22.md)
- [2026-10-23 AI_Learning 일일 검토](research/ai-learning/reviews/2026-10-23.md)
- [2026-10-24 AI_Learning 일일 검토](research/ai-learning/reviews/2026-10-24.md)
- [2026-10-25 AI_Learning 일일 검토](research/ai-learning/reviews/2026-10-25.md)
- [2026-10-26 AI_Learning 일일 검토](research/ai-learning/reviews/2026-10-26.md)
- [2026-10-30 AI_Learning 일일 검토](research/ai-learning/reviews/2026-10-30.md)
- [2026-11-01 AI_Learning 일일 검토](research/ai-learning/reviews/2026-11-01.md)
- [2026-11-03 AI_Learning 일일 검토](research/ai-learning/reviews/2026-11-03.md)
- [2026-11-04 AI_Learning 일일 검토](research/ai-learning/reviews/2026-11-04.md)
- [2026-11-05 AI_Learning 일일 검토](research/ai-learning/reviews/2026-11-05.md)
- [2026-11-08 AI_Learning 일일 검토](research/ai-learning/reviews/2026-11-08.md)
- [2026-11-09 AI_Learning 일일 검토](research/ai-learning/reviews/2026-11-09.md)
- [2026-11-10 AI_Learning 일일 검토](research/ai-learning/reviews/2026-11-10.md)

### 기타 보존 기록

- [예시 협업 프로젝트의 Hive 갱신 계획](research/example-project-hive-repair-0.11.0.md)
- [협업자 설치 선택권 검증](research/project-directives-collaboration-0.11.0.md)
- [0.11.0 통합 수용과 번호 공개 시험](research/refactor-release-qualification-0.11.0.md)
- [0.14.0 정식 출시·사용자 PC 적용](plans/0.14.0-stable-release.md)
- [0.14.0 감시 활성화의 결합과 재개](plans/details/usage-monitor-activation-0.14.0.md)
- [0.14.1 미발송 구독자 안내 초안](releases/0.14.1.subscriber.ko.md)
- [Aigent Hive v0.14.0 업데이트 내역:](releases/0.14.0.subscriber.ko.md)
- [0.14.0 정식 배포 근거](research/stable-release-0.14.0.md)

- [0.14.2 큰 파일 정리 결정](decisions/monitor-cleanup-0.14.2.md)·[활성 항목](archive/plans/overhaul-0.14.2.md)
- [OV142-001 버전 전환 근거](research/overhaul/OV142-001.md)
- [OV142-002 큰 파일 삭제 근거](research/overhaul/OV142-002.md)
- [OV142-003 정리 회귀와 이전판 자료 근거](research/overhaul/OV142-003.md)

- [0.14.2 출시 설명](releases/0.14.2.md)·[구독자 안내 문안](releases/0.14.2.subscriber.ko.md)
- [OV142-004 출시 문안과 검토 전 인계](research/overhaul/OV142-004.md)

- [OV142-005 병합 전 검토 보완](research/overhaul/OV142-005.md)
- [OV142-006 develop 병합 확인](research/overhaul/OV142-006.md)

- [OV142-007 공개 시험 근거](research/overhaul/OV142-007.md)
- [에이전트 작업 규칙 저장](plans/agent-orchestration-rules.md)
- [CI 시간 단축과 취소 낭비 감소](archive/plans/ci-speed-up.md)

- [OV142-008 정식 게시와 PC 갱신 근거](research/overhaul/OV142-008.md)

## 재정비 단계 3 개발 근거

- [기능 소속·역할 기본값 이전](architecture/subfunction-ownership.md)
- [OV150-002](research/overhaul/OV150-002.md) · [OV150-003](research/overhaul/OV150-003.md) · [OV150-004](research/overhaul/OV150-004.md) · [OV150-005](research/overhaul/OV150-005.md) · [OV150-006](research/overhaul/OV150-006.md) · [OV150-007](research/overhaul/OV150-007.md) · [OV150-008](research/overhaul/OV150-008.md) · [OV150-009](research/overhaul/OV150-009.md)
- [OV150-010](research/overhaul/OV150-010.md)
- [OV170 test.29 — 게시와 이 PC 설치 기록](research/overhaul/OV170-test29-local.md)
- [OV170 test.29 — 설치 뒤 실제 확인](research/overhaul/OV170-test29-session-checks.md)
- [OV170 test.29 — 앱 세션 P1과 Mac 확인](research/overhaul/OV170-test29-app-mac.md)
- [OV170 test.29 — 앱 세션 P2와 이 PC의 설치 상태](research/overhaul/OV170-test29-probe-p2.md)
- [OV170-428 P1 — 지식 파일의 "이 컴퓨터에만" 표시](research/overhaul/OV170-428-P1.md)
- [0.15.0 개발 초안](releases/0.15.0.md)
