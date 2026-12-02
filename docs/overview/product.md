# 제품 개요

<!-- AIGENT-HIVE:PUBLIC-STABLE version=0.16.1 release-date=2026-11-26 -->

## 목적

Aigent Hive: subscription-authenticated Codex, Claude Code, Gemini Antigravity 위의
provider-neutral 로컬 agent harness.

제공 범위:

- 일관된 user·project setup
- Approved Skill routing과 host별 thin projection
- Canonical Markdown knowledge와 durable role·run state
- Subscription usage safeguard
- Verifier-only judge와 attested release·transactional update contract
- Ownership·backup·rollback 기반 안전한 mutation

비소유 범위:

- Model runtime·provider API client·model/subagent process launcher
- Provider credential·subscription session
- OMX·OMC runtime state와 foreign guidance
- 미승인 optional third-party Skill
- Package-manager-owned executable

## 지원 범위

| 구분 | 현재 범위 |
| --- | --- |
| Operating system | macOS arm64·Intel, Windows x86_64 candidate runtime 검증; Linux musl x86_64·arm64 qualification 진행 |
| Agent host | Codex·Claude Code·Gemini Antigravity adapter |
| Live evidence | Codex·Antigravity 실제 호스트, Windows 11·Claude Code 2.1.322·Codex 실험실 왕복 확인. Claude 제품 설치는 시험 자료 한정 |
| Orchestration | 역할·작업 봉투 준비 제공, 자동 조율 비활성·활성화 경로 없음. 실제 작업자 실행은 호스트 소유, OMX·OMC 신규 의존성 없음 |
| Model access | 사용자의 subscription-authenticated host session |
| Data | Local-first tracked text, disposable SQLite |
| Consumer shell | Unix shell, Windows PowerShell 5.1, `cmd.exe`; PowerShell 7 불필요 |

정확한 current evidence: [CURRENT](../state/CURRENT.md).

## 핵심 원칙

- **Provider-neutral:** 공통 contract 우선, host별 파일은 projection
- **실행 경계:** Hive는 durable event·scheduler·lease·cancel·team·goal 판단 소유, host는 model·subagent 실행 소유
- **Text 정본:** Markdown·YAML·TOML canonical, SQLite 재생성 가능
- **사용자 data 보호:** ownership, staging, diff, backup, rollback, validation
- **명시적 동의:** Optional Skill·fallback hook·외부 설치의 preview와 approval
- **Artifact 분리:** Source workspace, release bundle, installed harness 분리
- **Credential boundary:** Provider API key 요청·저장·전달 없음
- **지식 보존:** 간소화 시 valid knowledge 이동, deprecated knowledge만 제거

## 주요 기능

| 기능 | 보장 | 상세 |
| --- | --- | --- |
| 결정적 setup | Typed answer·capability evidence 검증, manifest-owned path만 activation | [Source layout](../architecture/source-layout.md) |
| User onboarding | Language-first setup, selected host·Skill projection, user-root preference | [ADR-0012](../decisions/ADR-0012-global-onboarding-shared-index.md) |
| Project onboarding | Global preference 상속, unresolved essential question만 확인 | [ADR-0009](../decisions/ADR-0009-user-plugin-project-knowledge-boundary.md) |
| Skill routing | Bounded knowledge retrieval 뒤 simple-question isolation과 최소 approved Skill 선택 | [Skill consent](../architecture/skill-consent.md) |
| Prompt refinement | Explicit prompt intent의 `refine-only`, ordinary prompt hidden rewrite 금지 | [Product decisions](../decisions/product-release-decisions.md) |
| Knowledge | Canonical Markdown, shared disposable SQLite FTS5 RAG, cross-project provenance와 portable bundle | [ADR-0016](../decisions/ADR-0016-global-knowledge-rag.md) |
| Persistent role·run | Role identity·handoff·criterion·owner pin과 fresh-session recovery | [Role](../architecture/role-lifecycle.md) · [Run](../architecture/run-lifecycle.md) |
| 반복 실행 | Default-off Hive-native scheduler·receipt·cancel·team·multi-goal 계획 | [ADR-0019](../decisions/ADR-0019-hive-native-iterative-execution.md) |
| Usage guard | Native-first sensor, configured Hive target only, automatic dispatch fail-closed | [Installed policy](../guides/installed-usage-guard.md) |
| 실행 중 중단·알림 | 선택형 Windows 11 x64·Codex26.1013.4894.0·26.1016.6573.0의 하한·실제 초기화·60초 조회 공백 중단, 앱 유지·직접 재개·이유 안내 | [0.13.1 안내](../releases/0.13.1.md) |
| Judge quorum | Clean-context package와 detached Ed25519 verification | [Judge boundary](../architecture/judge-trust-boundary.md) |
| Release·update | Attestation·local integrity, version gate, backup·journal·recovery | [Release boundary](../architecture/release-update-trust-boundary.md) |
| Direct install | npm과 digest-pinned curl·PowerShell·CMD channel | [`0.16.1` release](../releases/0.16.1.md) |

## Artifact 흐름

```mermaid
flowchart LR
    A["Source workspace"] --> B["Release bundle"]
    B --> C["Installed consumer harness"]
    C --> D["Hive-native canonical control"]
    D --> E["Declarative execution envelope"]
    E --> F["Authenticated host-native executor"]
    F --> G{"Supported exact hook event + scoped consent?"}
    G -->|"yes"| I["Project-local lifecycle hook"]
    G -->|"no"| J["Direct receipt path"]
```

## Version·release 상태

- Current public stable version: `0.16.1` (released 2026-11-26)
- `0.16.1`: 삭제·이동된 프로젝트 폴더, 바뀐 검색 결과, 쓰기 전에 멈춘 지식 기록, 지식 폴더의 잡파일, 충돌로 남은 세션 조정 잠금으로 인한 지식 명령 차단 수정
- `0.16.0`: 0.15.x 갱신 인증·자료 보존 수정, 바꾸기 전 자동 백업, 호스트 방향의 사용량 표시, 실험 단계 역할 간 메시지, Skill 이름 통합. Codex 중재 실제 동작 미검증
- `0.15.3`: AI에게 맡기는 프로젝트 설정(빈 폴더 질문·기존 프로젝트 탐색 뒤 제안), 능력 파일 없는 에이전트 미리보기·적용·검증, 대기 결과의 에이전트 경로, 설정 화면 가독성, 새 프로젝트 갱신 검증 수정, 한 턴의 여러 기억 묶음 기록·주제별 회수, 짧은 한국어 검색 개선
- `0.15.2`: Codex·Claude Code·Antigravity 동시 설치 안내, Claude 남은 등록 정리, Antigravity CLI 1.2.x 지원, 갱신·설치 실패 복구
- `0.15.1`: 쉬운 한국어·영어 명령 결과, 로컬 프로젝트 감지·한 번 확인, Hive 지식 기록 규칙, Skill 설명의 하는 일 표시
- `0.15.0`: 하위 기능 입구 9개·역할별 모델 설정·비활성 작업 봉투 미리보기, 기존 명령·고정 역할 보존
- `0.14.2`: 1 MiB 초과·128 MiB 이하인 오래된 감시 프로그램 정리 복구, 현재·직전·Windows 잠금 파일 보존
- `0.14.0`: 모델 없는 터미널 설정·저장 선택 재사용·취소 후 재개·자료 보존 제거·보호 설정 선택
- `0.13.1`: 기존 하한의 실행 중 중단·조회 회복·초기화 비교·보존 갱신 보정
- `0.13.0`: 선택형 Windows Codex 실행 중단·공식 로고의 알림 전용 창, 직접 재개 지원
- `0.12.0`: 기본 활성0% 보호·지식 관계 검증과 저장 보호·검색 오류 안내·시험판 출처 구분
- `0.11.1`: Codex 기본 스킬 중복 정리·Windows Claude 전역 설치 수정·안전 진단과 설정 복구 안내
- `0.11.0`: 선택형 Hook 파일 보호·긴 대화 지침 복구·오래된 안정판 프로젝트 갱신·사용량 리셋 중단
- `0.10.1`: authenticated general harness migration and immediate same-session usage-threshold rechecks without disabling protection
- `0.9.4`: 교차 프로젝트 명시 지식 조회, index-time 일반 지식 자동 승격과 harness 개선
- Major: exact 사용자 지시 전 자동 준비·추론 금지

관련 문서:

- [Version lifecycle](../decisions/ADR-0006-version-lifecycle.md)
- [`0.8.0` release scope](../decisions/ADR-0013-0.8-release-scope.md)
- [License](../licensing.md)
