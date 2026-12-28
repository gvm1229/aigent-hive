# 스킬 모음

설치 제품용 Skill의 이름·기능·사용 예시 정본. Aigent Hive source 개발도 같은 제품 Skill 사용.
명시 유지보수자 요청의 비출하 source-project `update-summary|draft-devlog`는 이 제품 목록과 분리.
이름 이관 구현: [`SIL-008–015`](archive/plans/foundations/skill-identity-localization.md). 호출 형식:
`$aigent-hive:<Skill 이름>`.

## 이름 원칙

- Active Skill: 설치 제품의 단일 목록만 유지
- Source 전용 Skill: 비출하 `update-summary|draft-devlog|autonomous-workflow|orchestrator` 4건. 경로: `.agents/skills/<name>/`; 제품 catalog·release bundle·consumer projection 제외. `autonomous-workflow`·`orchestrator`는 0.17.0부터 같은 본문의 제품 Skill도 존재(본문 동일 계약 시험)
- 제품 이름: 사용자가 인식할 기능 중심
- 모든 Hive Skill: 선택 언어·host와 무관하게 설명 첫머리에 `(정본 영문 ID)` 표기
- 폐기 ID: scope가 지정된 one-to-one·merge·split 이관 입력으로만 허용
- Historical release byte: 변경 금지

## 제품 Skill 목록

| Skill 이름 | 기능 | 사용 예시 |
| --- | --- | --- |
| `quick-answer` | 별도 조사 없는 독립 질문 응답 | `rehash` 명령 의미 설명 |
| `project-setup` | 저장소 근거를 활용한 안내형·자동 프로젝트 설정 | 저장소 최소 질문 설정 |
| `ai-slop-cleaner` | 코드·문서·디자인의 AI 티 정리, 수정 전 계획 확인 | 변경 파일의 중복 wrapper·반복 문단·카드 속 카드 정리 |
| `design-curate` | 동봉 디자인 원본으로 웹 디자인 방향·시안·점검, 원본끼리 부딪히는 지시 정리 | 새 화면 방향 정하기 |
| `humanize-kor` | 의미·수치·인용·링크를 보존하는 기존 한국어 text 윤문과 긴 한국어 초안의 작성 규칙 | 번역투가 있는 한국어 문서의 보수적 윤문 |
| `autonomous-workflow` | 중간 질문 없이 끝까지 진행. 시작할 때 끝 조건 한 줄(검사 명령 하나, 기대 결과, 최대 턴 수)을 정하고 앱의 목표 모드 사용. Codex는 에이전트가 켜고, Claude Code와 Antigravity는 준비된 `/goal` 한 줄을 사용자가 처음에 한 번 전송. 마지막 변경 뒤 검사 명령을 직접 실행해 종료 번호 보고. 권장안이 분명하고 되돌릴 수 있는 선택은 스스로 결정하고 질문·선택지·고른 것·이유를 기록. 혼자 할 일이 모두 끝나면 결정 기록과 사용자가 정할 질문을 한 번에 표시. 뒤의 모든 일을 막는 문제만 바로 질문 | 자리를 비운 동안 작업 끝내기. [믿고 맡기기 안내](guides/trusted-workflow.md) |
| `orchestrator` | 독립 작업을 이 컴퓨터의 로컬 작업자 세션에 나눠 주고 작업자 상한(기본 3) 안에서 자리를 채우며 PR 검토·병합. 병합이 없는 차례와 알림으로 깨어난 차례를 포함해 매 차례 끝에 진행률을 "63% (24/38)"처럼 보고. 진행 중·배정 대기·선행 대기 개수도 함께 표시. 깨어날 때마다 지금 시작할 수 있는 작업을 계획 파일에서 다시 찾아 빈자리에 바로 배정. 남긴 작업에는 이유 표시. 작업자 세션 하나에는 작업 하나만 배정하고 다른 작업은 새 세션에서 시작. 멈춘 작업자는 같은 작업을 이어 할 때만 되살리기. 지휘 세션 말고는 모델 표의 1등급 모델 사용 금지. 로그인·키 생성처럼 사용자가 직접 할 일의 안내는 `> USER HERE <` 세션 하나에 모아 표시. 같은 프로젝트의 다른 활성 세션에 메시지를 보내 작업 범위와 병합 순서를 조율(그 세션을 멈추지 않음). 새 세션은 `hive session slot watch`가 60초마다 사용량 없이 확인. Claude Code에서 자리 예약(번호표) 없이 새 작업자를 시작하면 한 번 거부하고, 예약 뒤 다시 시작(Codex·Antigravity는 확인 불가). 다른 지휘 세션이 있으면 지휘를 옮길지 한 번 질문. 작업자의 질문은 지휘 세션이 모아 사용자에게 한 번에 전달하고 답을 작업자에게 전달. `autonomous-workflow`를 함께 켠 때만 지휘 세션이 직접 답하고 기록. 클라우드 세션 시작 없음. Claude Code에서 직접 부르면 세션 제목 앞에 `[orchestrator]` 표시(CLI는 훅, 데스크톱 앱은 앱의 이름 변경 도구). Codex·Antigravity는 훅 출력에 세션 이름 항목이 없어 표시 없음. 자리 기록은 `hive session slot`, 모델은 `hive roster models` | 준비된 계획 항목 여러 개를 병렬로 처리 |
| `orchestrator-cloud` | 사용자가 부를 때만 사용. `orchestrator`와의 차이는 하나: 클라우드에서 돌릴 수 있는 작업은 클라우드 세션·작업 이슈로, 이 컴퓨터가 필요한 작업만 로컬 작업자로 전달. 클라우드 세션 제목은 `[cloud]`로 시작하고 질문과 답은 PR 댓글로 교환. 나머지 규칙은 모두 `orchestrator` 본문 그대로 | "orchestrator-cloud로 클라우드에서 돌려 줘" 명시 요청 |
| `overclock` | 사용자가 명시 요청할 때만 지휘 세션의 작업자 상한을 잠시 해제(`hive overclock`)하고, 켠 직후 시작할 수 있는 작업을 모두 배정. 자동 작업 제한·디스크 보호는 유지. [사용 안내](#overclock-잠깐-작업자-더-띄우기) | 급한 작업이 많을 때 overclock 명시 요청 |
| `wrap-up` | 세션 마무리. 새 일은 시작하지 않고 도는 작업을 끝까지 마친 뒤 결과 보존, 다음 세션용 인계 작성, 닫아도 안전한지 판정. 새 세션에 붙여 넣을 프롬프트 제공(기본 영어), 맨 끝에 PC를 꺼도 되는지 색 줄로 표시 | "세션 마무리해 줘", 다른 AI 세션으로 넘기기 전 |
| `custom-subagent-create` | Codex·Claude custom subagent profile 추천·동의·생성 | 구현·검증 역할의 제한된 profile 생성 |
| `knowledge-manage` | 기존 Hive 지식의 검사·색인 재생성·명시 정리, 검토된 지식의 전역 공유, 컴퓨터 간 이전 | Wiki link 검사, 배포 규칙 전역 공유, 새 컴퓨터로 지식 이전 |
| `knowledge-capture` | 대화 종료 전 나중 작업에 도움이 되는 사실·선호·방식의 안전한 기록, 사용자가 고른 저장소·폴더의 검토된 지식 추출 | PR 전 Clippy 실행 규칙 기록, 저장소 규칙·결정의 Wiki 반입 |
| `prompt-refine` | 실행 전 승인용 prompt 정리·개선 | Codex 실행용 prompt 개선 |
| `research-best-practices` | 공식 자료 중심의 최신 모범 사례 조사 | Rust 자동 update 모범 사례 조사 |
| `knowledge-recall` | 현재 질문·작업에 도움 되는 Hive 지식의 제한 조회 | 기존 출시 결정 검색 |
| `usage-monitor` | 전역·project별 사용량 모니터 상태·사용자 선택 기준 관리 | 특정 project의 조기 중지 한도 설정 |
| `ship` | 저장소 규칙을 읽고 변경을 독립 관심사별로 검증·commit·선택적 push | 큰 변경을 기능·문서·release commit으로 분리 |
| `amend-directive` | 전역·project·Hive source의 사용자 수정 가능 agent behavior 변경 | Setup의 사소한 승인 질문 금지 |
| `user-setup` | 언어·Wiki·host·Skill·사용량 모니터 전역 설정 | 전역 Aigent Hive 설정 변경 |
| `project-transition` | 구조·major version이 다른 프로젝트 이관 | Project의 다음 major 형식 이관 |
| `product-update` | 설치된 Aigent Hive 자체 갱신 | Aigent Hive 최신 stable update |
| `project-refresh` | 사용자 수정을 보존하는 project Hive 파일 갱신 | Project의 current Hive format refresh |
| `advisor` | Claude·Codex·Antigravity 공통 읽기 전용 아키텍처·코드베이스 조언, 독립 Judge 요청 준비 및 증거 확인 | 설계·위험 검토, 파일 수정 없는 코드베이스 조언, 명시적 독립 review 확인 |
| `athena` | 작업 계획과 완료 기준을 구현 전에 저장하고 결과를 별도로 검토 | 아테나 호출 |
| `artemis` | 코드 변경 없이 자료를 조사하고 문제 원인을 진단 | 아르테미스 호출 |
| `hephaistos` | 저장한 계획을 구현하고 결과 코드를 정리 | 헤파이스토스 호출 |
| `apollon` | Hive 지식을 저장·검색·관리하고 다른 컴퓨터로 이전 | 아폴론 호출 |
| `eileithyia` | 사용자나 프로젝트의 Hive를 설정하고 업데이트를 설치 | 에일레이티이아 호출 |
| `poseidon` | 여러 작업의 역할을 배정하고 작업 간 인계를 기록 | 포세이돈 호출 |
| `demeter` | 글을 쓰고 다듬으며 요청문과 프롬프트를 정리 | 데메테르 호출 |
| `aither` | 사용량을 확인하고 사용량 모니터 기준을 관리 | 아이테르 호출 |
| `hades` | Hive가 만든 임시 파일을 알아서 정리하고 저장 공간을 측정하며 정리할 파일을 미리 보여 줌 | 하데스 호출 |
| `aphrodite` | 웹 화면을 디자인하고 디자인 Skill끼리 부딪히는 지시를 정리하며 원본에 맞춰 갱신 | 아프로디테 호출 |

하위 기능 9개 입구: 정본 이름·별칭 명시 요청 전용, 일반 작업 문구는 기존 전문 Skill 소속. `harness/subfunctions.toml`에서 위 하위 기능 입구 행 생성, 기존 기능·승인 경계 유지. 소스 개발 브랜치의 추가 항목이며 공개 안정판의 설치 범위는 README 안내 기준. [기능 소속·역할 이전](architecture/subfunction-ownership.md) 참조.

## overclock: 잠깐 작업자 더 띄우기

평소 지휘 세션이 띄우는 작업자는 설정에서 고른 수(기본 3개)까지.
급한 일이 많을 때 overclock을 켜면 이 숫자 제한이 잠시 해제.

켜는 법: 에이전트에게 "overclock 켜 줘" 요청, 또는 직접 실행.

    hive overclock on            # 4시간 동안
    hive overclock on --for 8h   # 8시간 동안(최대 24시간)
    hive overclock off           # 바로 끄기
    hive overclock status        # 지금 상태

조심할 점: 작업자가 많을수록 사용량과 디스크 공간이 빨리 감소.
그래서 overclock은 아래 가운데 하나라도 먼저 오면 자동 종료.

- 정한 시간이 지났을 때(기본 4시간)
- 맡긴 일이 끝났을 때
- 사용자가 껐을 때
- 디스크 여유 공간이 전체의 10% 아래로 내려갔을 때
- 자동 작업 제한에 닿았을 때
- 지휘 세션이 30분 동안 "아직 일하는 중" 신호를 보내지 않았을 때
- 다른 지휘 세션이 일을 넘겨받았을 때

overclock이 켜져 있어도 사용량 모니터의 자동 작업 제한과 디스크 보호는 그대로 적용. 풀리는 것은 작업자 수의 숫자 제한뿐.
Claude 데스크톱 앱에서 AI가 옮겨 적은 사용량에 걸리는 제한(기본 3명)도 함께 해제. 단, 새 작업자마다 바로 전에 잰 사용량 필요.
끝나도 이미 일하는 작업자는 계속 진행, 새 작업자만 다시 원래 수까지.
켜고 끈 시각과 꺼진 이유의 기록 위치: `.hive/runtime/orchestrator/overclock-history/`.
에이전트가 overclock을 켜는 경우는 사용자가 먼저 요청했을 때뿐.

## Source Skill 폐기 경로

| 폐기 source 이름 | 제품 경로 |
| --- | --- |
| `source-answer` | `quick-answer` |
| `source-project-setup` | `project-setup` |
| `source-code-polish` | `ai-slop-cleaner` |
| `source-ralph-loop` | `autonomous-workflow` |
| `source-knowledge-import` | `knowledge-capture` |
| `source-knowledge-maintain` | `knowledge-manage` |
| `source-knowledge-capture` | `knowledge-capture` |
| `source-prompt-refine` | `prompt-refine` |
| `source-research-best-practices` | `research-best-practices` |
| `source-knowledge-recall` | `knowledge-recall` |
| `source-commit-work` | `ship` |
| `source-amend-directive` | `amend-directive` |
| `source-review` | Wiki 질문은 `knowledge-recall`; code·Git 근거 확인은 기본 읽기 도구 |
| `source-knowledge` | 조회 `knowledge-recall`; 관리 `knowledge-manage`; 기록 `knowledge-capture` |

## 병합 결정

- `auto-setup-project` + `setup-project` → `project-setup`: 동일 목적의 질문 방식 통합
- `manage-wiki` + `maintain-knowledge` → `knowledge-manage`: thin router와 실제 관리 작업 통합(`0.16.0` 이전 이름 `knowledge-maintain`)
- `manage-usage`와 이전 사용량 Skill → `usage-monitor`: 단일 설정·정책 resolver
- `hive-commit` + source Git workflow → `ship`: universal workflow와 저장소별 규칙 분리
- `hive-directive-amend` → `amend-directive`: 사용자 수정 가능 behavior와 immutable safety 경계 분리
- `source-review` 제거: Wiki 조회와 기본 read-only repository inspection으로 분리
- `source-knowledge` 제거: 기존 세 knowledge Skill과 `hive source-wiki` CLI route로 분리

## 유지할 분리

- `knowledge-recall` / `knowledge-capture` / `knowledge-manage`: 읽기 전용 조회, 새 지식 기록, 기존 지식 관리의 범위와 권한 차이
- `project-refresh` / `project-transition`: 일반 갱신과 구조 이관의 복구 위험 차이

## 범용화 경계

- `ship`: current repository의 `AGENTS.md`·Git guide·branch protection·검증 명령을 읽어 적용.
  Aigent Hive의 `develop`·`main` 규칙은 제품 Skill에 포함하지 않고 이 저장소 문서에만 유지
- `amend-directive`: 사용자 또는 repository가 소유한 directive와 Hive-owned marker만 preview 뒤
  수정. 서명된 release·plugin cache 직접 수정 금지. Aigent Hive source root에서는 tracked
  `.agents/directives/`와 canonical `harness/`를 repository 지침에 따라 함께 수정 가능
- Rust 강제 경계: path ownership, signature, credential, provider API 금지, foreign byte 보존 같은
  안전 규칙. 대화 말투·setup 질문·workflow preference 같은 behavior는 directive로 수정 가능
- Source Wiki: `hive-source.json`을 발견한 제품 knowledge Skill이 consumer command 대신
  `hive source-wiki` CLI로 route. 별도 source Skill 필요 없음

## `hive-loop-engineering` 계보

`hive-loop-engineering` → current `engineer-run` → product `verified-workflow`(0.10.0–0.16.x) → `autonomous-workflow`(0.17.0). Hive의 반복 상태 명령은 0.17.0에서 삭제, 반복은 앱의 `/goal`이나 `autonomous-workflow` Skill. `hive orchestration` CLI는 유지

## `0.10.0` 이름 이관

- `knowledge-import` → `knowledge-scan`; 기존 지식의 컴퓨터 간 이전은 `knowledge-transfer`

- `ralph-loop`와 `iterative-execution` → `verified-workflow`(0.17.0부터 `autonomous-workflow`)
- `package-review` → `judge-evidence`
- Retired 이름: routing compatibility만 제공
- Successful upgrade: authenticated retired Skill artifact·projection `0건`

## `0.16.0` 통합

| 옛 이름 | 새 이름 | 새 Skill 안 위치 |
| --- | --- | --- |
| `knowledge-scan` | `knowledge-capture` | 저장소 스캔 `references/scan.md` |
| `knowledge-maintain` | `knowledge-manage` | 정비 `references/maintenance.md` |
| `knowledge-promote` | `knowledge-manage` | 공유 `references/promote.md` |
| `knowledge-transfer` | `knowledge-manage` | 이전 `references/transfer.md` |
| `run-checkpoint` | `run`(0.17.0부터 `athena`) | 저장 `references/checkpoint.md` |
| `run-handoff` | `run`(0.17.0부터 `athena`) | 인계 `references/handoff.md` |
| `run-resume` | `run`(0.17.0부터 `athena`) | 재개 `references/resume.md` |
| `judge` | `advisor` | 기본 조언 `SKILL.md` / 반대 검토 `references/adversarial.md` |
| `adversarial-judge` | `advisor` | 반대 검토 `references/adversarial.md` |
| `judge-evidence` | `advisor` | 증거 검증 `references/evidence.md` |

- 기준: 같은 대상·권한 단위로 묶음. 읽기 전용 조회, 새 지식 기록, 기존 지식 관리를 분리
- 옛 이름 호출: 새 Skill 설명과 본문의 옛 이름 안내, 새 이름과 위치 한 번 안내 뒤 계속
- 이전 단계 기록: `0.10.0`의 `knowledge-import`·`package-review` 이관도 최종 이름으로 직접 연결
- 갱신: 인증된 옛 Skill 폴더 제거, 사용자 수정·외부 파일 보존과 충돌 보고

## `0.17.0` 이름 이관

- `verified-workflow` → `autonomous-workflow`(이름 변경, 유지관리자 2026-11-28 결정: 두 달간 사용 기록 없음)
- `code-polish` → `ai-slop-cleaner`(이름 복원과 대상 확대: 코드·문서·디자인, 유지관리자 2026-11-28 결정). `clean-ai-slop`도 새 이름으로

### 폐기한 Skill 3개

기준(유지관리자 2026-12-21 결정): 사용자가 직접 부르는 기능만 Skill로 유지. AI 에이전트만 쓰는 절차는 그 일을 맡은 Skill의 참조 파일.

| 폐기한 Skill | 이어받은 Skill | 달라진 점 |
| --- | --- | --- |
| `team-execution` | `orchestrator` | 병렬 작업은 `orchestrator` 하나로. `hive msg`·`hive stop` 중개 절차는 `poseidon`의 `references/mediation.md` |
| `multi-goal` | `orchestrator` | 여러 목표는 `orchestrator`·`athena`·`autonomous-workflow` 조합 |
| `run` | `athena` | 저장·인계·재개·정책 검토 절차는 `athena`의 `references/`. `hive run`·`hive role handoff` 명령은 그대로 |

- 갱신: Hive가 만든 그대로인 옛 사본만 삭제. 사용자가 고친 사본과 다른 곳에서 온 같은 이름의 Skill은 보존
