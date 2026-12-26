# Agent 지침 ownership

## 목표

- Entry file: 짧은 router와 항상 필요한 안전 경계
- 상세 규칙: 작업별 단일 canonical directive
- Rust renderer·host projection: canonical source의 생성 결과
- Historical base: 검사 전용 immutable bytes

## Source 규칙

| Rule ID | Canonical owner | Entry 요약 허용 |
| --- | --- | --- |
| `behavior` | `.agents/directives/01-behavior.md` | 언어·활성 version·continuation 중단 3조건·쉬운 설명 |
| `architecture` | `.agents/directives/02-architecture.md` | Provider API·credential 금지 |
| `git-release` | `.agents/directives/03-workflow.md` | develop 우선 통합·안정판 version별 명시 승인 |
| `documentation-state` | `.agents/directives/04-documentation-state.md` | 계획·fact route |
| `security` | `.agents/directives/05-security-safety.md` | 사용자·외부 byte 보존 |
| `session` | `.agents/directives/06-session-coordination.md` | 자동 편집 route |
| `usage` | `.agents/directives/07-installed-usage-monitor.md` | source task preflight |
| `human-style` | `.agents/directives/08-human-documentation-style.md` | 사람용 문서 route |

## 소비자 규칙

| Rule ID | Canonical owner | Generated projection |
| --- | --- | --- |
| `project-behavior` | `harness/directives/00-project-harness.md` | `.agents/directives/00-project-harness.md` |
| `project-knowledge` | `harness/directives/01-project-knowledge.md` | `.agents/directives/01-project-knowledge.md` |
| `project-upgrade` | `harness/directives/02-project-upgrade.md` | `.agents/directives/02-project-upgrade.md` |
| `project-session` | `harness/directives/03-session-coordination.md` | `.agents/directives/03-session-coordination.md` |
| `user-completion` | `crates/hive-cli/src/user_directives.rs` | Codex·Claude·Antigravity 사용자 marker |

`harness/template/AGENTS.md.jinja`: route·identity·항상 필요한 안전 요약만 소유.
`verified-workflow`: 실행 생성·검증·재시도·Judge 절차 소유. 소스는 `01-behavior`·`04-documentation-state`, 소비자는 `00-project-harness`의 연속 실행·종료 정책 참조.

- 소스 종료 기록: 실제 실행 대상·식별자·지문·작업 기준 연결과 `run closure` 결과 확인
- 소비자 종료 기록: 요청 전체와 실행 결과 대조, 명령 성공과 작업 완료 구분
- 소스 루트의 소비자 상태 생성 금지 유지. 격리 수용 성공을 실제 작업 완료 근거로 대체 금지

## 중복 허용

설명 정본: `01-behavior.md#explanation-policy`. 사용자 대화와 모든 설명형 글에 적용,
`08-human-documentation-style.md`에서 참조. 쉬운 말·용어 풀이·정확성 보존 규칙의 중복 복사 제외.

- Entry router의 한 문장 안전 요약과 canonical owner
- 영어·한국어 사용자 marker의 동일 의미 projection
- Canonical Skill과 host별 byte-identical projection
- Historical `harness/project-bases/**`·`harness/user-bases/**`

그 밖의 활성 surface normalized 규범 문장 중복: 허용 `0건`.

## 크기 기준

| Surface | 기준 |
| --- | ---: |
| Source `AGENTS.md` | 8KiB 이하 |
| 소비자 `AGENTS.md` Hive block | baseline 13,856 bytes 대비 50% 이상 축소 |
| Source `.agents/directives/*.md` 합계 | baseline 66,849 bytes 대비 25% 이상 축소 |

## 단계별 읽기와 계획 인계

- 상위 지침은 적용 조건과 공통 경계, references는 해당 작업 절차 소유. 링크의 재귀적 일괄 로드 금지
- 계획 작성: [인계 계약](../../.agents/directives/references/planning-contract.md). 구현자: 현재 소유 단계·선행 조건·검증만 확인, 계획 작성 설명의 반복 로드 제외
- Git·출시·작업 복제본, 지식·실행 종료, 문체 예시·설치/삭제는 각 조건에서만 참조
- [읽기 목록과 상한](../../.agents/directives/read-budgets.json)은 검사기용 자료. 에이전트가 매번 읽을 추가 지침은 아닌 구분
- 규칙 작성 규약: [rule writing](../../.agents/directives/references/rule-writing.md). 예외는 같은 항목, 참조는 좁히기만, 주인 파일 하나, 승인 경계 규칙에만 ID(`gate/release-approval`)
- [승인 언급 줄 목록](../../.agents/directives/approval-mentions.json): 승인·질문 낱말이 든 지침 줄 전체. 실제 줄과 다르면 `check-agent-directives.py` 실패, 목록 갱신 때 모든 줄을 함께 검토하는 장치. 모순 판단은 불가, 낱말 목록 밖 표현은 미탐(OV170-076 S14)
- 바이트 수는 선언된 파일 묶음 전체로 계산. 참조 저장량도 별도 집계, 실제 과금 토큰·모델 추론 비용과 구분
- 비파괴 소스 문서/검사기 변경은 관련 문서·정적 계약·검사기 시험으로 검증. 제품·설치·서명·소유권 강제·출시 권한·배포 흐름은 기존 제품/출시 검증 유지
