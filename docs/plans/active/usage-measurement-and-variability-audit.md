# 사용량 측정 재설계와 "변수 많은 기능" 점검

> Plan version: 미정(유지관리자 결정 뒤 지정)
> Scope: product
> State: 2026-12-21 초안, 계획 세션. `PLAN.md` 미등록. 코드 변경 없음

## 0. 한 줄 요약

판단은 AI 에이전트, 판단의 근거는 코드 담당. 사용량 측정은 "근거"이므로 코드의 직접 측정 필요. 지금 Claude 데스크톱 앱의 사용량은 에이전트가 도구를 불러 숫자를 옮겨 주는 방식(relay)에 의존. 이 방식은 근거를 에이전트 손에 맡기는 구조라 교체 필요.

## 1. 원칙: 근거는 코드, 판단은 에이전트

### 1.1 출처

Lauren Tan(poteto)의 발표 "All Code Is Slop (Except Mine)"(AI Engineer Code Summit, 2026-11). 자동 받아쓰기 원고 기준.

- 신뢰의 층 순서(아래에서 위로): ① 코드 구조·API 설계 ② 정적 검사(lint, 타입, 컴파일러, 시험) ③ 실행·형식 검증 ④ 글로 쓴 규칙(지침·Skill·AGENTS.md, "판단이 필요한 것") ⑤ 사람 검토. 앞의 두 층은 "결정적(deterministic)" 층. 결정적의 뜻: 같은 입력에 늘 같은 결과.
- 에이전트를 한 번 고쳐 줄 때마다 "규칙 한 줄을 더 쓰지 말고, 결정적 검사로 만들라". 이유: "코드로 있을 때 훨씬 재현 가능"
- 가장 좋은 것은 잘못된 선택을 구조로 없애는 것이다("categorically eliminated").
- 확인 도구는 고정된 코드로 둔다. 에이전트가 매번 새 스크립트를 쓰게 하면 세션마다 달라지기 때문이다(redreamality 해설).

출처: [sozai 원고](https://sozai.app/transcript/all-code-is-slop-lauren-tan-spacexsi/index.md), [redreamality 해설](https://redreamality.com/blog/lauren-tan-poteto-trust-before-parallel/), [aiengineerguide](https://aiengineerguide.com/til/all-code-is-slop-except-mine-by-lauren-tan/), [webreactiva](https://www.webreactiva.com/blog/all-code-is-slop-poteto). 원고는 자동 생성이라 낱말 오류 존재. 층 순서는 redreamality만 다르게 기술.

### 1.2 Hive에 옮긴 규칙

| 종류 | 누가 맡나 | 예 |
| --- | --- | --- |
| 사실(근거): 남은 사용량, 파일 상태, 버전, 서명, 백업 위치, 바뀐 항목 목록 | 코드. 실패하면 "모름"이라고 정직하게 답함 | 사용량 측정, 거래 기록 |
| 경계(안전선): 덮어쓰기 전 백업, 자동 작업 허가, 하한 | 코드. 우회 불가 | 사용량 보호 훅, 사전 백업 |
| 판단: 여러 상태를 합치기, 사용자 뜻 해석, 경우의 수가 열려 있는 일 | AI 에이전트. 단 입력은 코드가 만든 사실만 씀 | Q4 백업 복원, Q5 옛 자료 이전(ADR-0031) |

한 줄 규칙: **근거는 굳게, 판단은 무르게**(Hard ground, soft judgment). 판단의 코드 고정 금지. 이 규칙을 어기는 잘못 두 가지와 연결 결함 한 가지에 각각 이름 부여.

- **무른 근거(Soft ground)**: 굳어야 할 근거·안전선이 실행 중인 에이전트의 도구 호출·글 규칙에 기댐. 비싸고(토큰), 빠뜨리기 쉽고, 세션마다 결과 상이. 예: 이번 사용량 relay
- **코드에 박은 판단(Hard-coded judgment)**: 물러야 할 판단, 곧 경우의 수가 열린 판단을 CLI 코드가 혼자 처리하려 함. 준비 못 한 경우에서 실패. 예: Q4·Q5(ADR-0031로 에이전트에 넘김)
- **끊긴 선(Dead wire)**: 코드끼리 연결이 끊긴 결함. 도움말엔 있는데 실행 안 되는 명령, 쓰는 곳과 읽는 곳이 다른 상태 파일, "성공"이라 답하고 효과 없는 명령. 예: 2.3의 결함 3개

코드에 박은 판단을 에이전트에 넘길 때도, 에이전트가 보는 사실(백업 위치, 차이 목록)은 코드가 생성. 문서·PR·검토에서 이 세 이름을 그대로 쓴다.

## 2. 이번 사용량 문제

### 2.1 지금 relay 방식을 고른 이유

[OV170-171](../../research/overhaul/OV170-171.md)과 결정 35 기준.

- 데스크톱 앱 Code 탭에는 상태 줄(statusline) 없음. 그래서 터미널처럼 상태 줄이 사용량을 파일로 남기는 길도 없음.
- 앱이 주는 공식 경로는 에이전트용 도구 `get_usage` 하나뿐.
- 스스로 정한 선: "제공자 API 호출 0건, 비공개 주소·쿠키·인증 파일 읽기 0건". 사용자 전역 지침의 "제공자 API 자격 증명 요청 금지, Hive를 대신한 모델 제공자 API 호출 금지"를 넓게 읽은 결과.
- 그래서 남은 길: "에이전트가 `get_usage`를 부르고 그 답을 `hive usage relay`로 넘김".

### 2.2 평가: 좋은 해법이 아님

| 문제 | 설명 |
| --- | --- |
| 근거를 에이전트에 맡김(무른 근거) | 자동 작업을 시작할 때마다 에이전트가 도구 2–3개를 정확한 순서로 호출 필요. 빠뜨리거나 틀리면 정지 |
| 비용 | 매번 도구 호출과 JSON 복사로 토큰을 쓴다 |
| 120초 유효 | 측정이 2분 뒤 소멸. 그래서 같은 일의 계속 반복 필요 |
| 실제로 연결이 끊김 | 2026-12-21 이 PC(Windows 11, 0.17.0-test.24)에서 직접 경험. 아래 2.3 |
| "쓴 뒤에만 측정" | 상태 줄 방식은 에이전트가 한 번 답해야 값 생성. 오래 쉬다 처음 입력한 때는 값이 없거나 낡은 값. 그런데 5시간 창은 첫 입력부터 시작하므로, 쉬고 온 직후가 오히려 가장 여유가 많은 때. 기록이 없다는 것을 `unknown`으로 처리해 막는 것은 정반대 동작 |

### 2.3 이 PC에서 확인한 결함 3개(2026-12-21)

1. 훅은 `~/.hive/runtime/usage-guard/tools/claude.json`만 읽는다([reading.rs](../../../crates/hive-cli/src/usage_guard_tools/reading.rs)). relay는 프로젝트의 `.hive/runtime/usage-guard/targets/.../relayed/`에 쓴다. 서로 다른 곳이라 relay를 해도 훅이 못 본다. 데스크톱 앱에는 상태 줄이 없어서 훅이 읽는 파일 자체가 부재.
2. `hive usage authorize`와 `hive usage exception`이 [main.rs](../../../crates/hive-cli/src/main.rs)의 연결 목록에 빠져 있어 실행되지 않는다("usage requires the check or probe-native action").
3. `hive usage session --action disable`은 "성공"이라고 답하지만, 훅의 `decide()`는 세션 설정 무시.

결과: 데스크톱 앱에서는 사용량이 넉넉해도 하위 에이전트·새 세션 시작이 늘 차단. 임시 조치로 Claude 보호 방식을 `hard-cap`으로 바꿔 둠(되돌리기: `hive usage-guard set --mode auto --tool claude`, 백업 `F:\hive-backups\2026-12-21-usage-guard-mode\`).

## 3. 새 설계: 기록 없이 코드가 직접 재기

### 3.1 원천 후보

| 후보 | 기록 없이 됨? | 에이전트 필요? | 평가 |
| --- | --- | --- | --- |
| C1. Claude OAuth 사용량 주소 `GET https://api.anthropic.com/api/oauth/usage` | 됨. 서버가 계정 값을 바로 줌. 5시간 창이 시작 전이면 그 창은 비어 있음 | 아니오 | **권장.** Claude Code의 `/usage` 화면과 여러 공개 도구(cship, claude-usage, burnrate, clauth)가 쓰는 길. 모델 호출이 아니라 토큰 소모 없음 |
| C2. 상태 줄 기록(지금 터미널 방식) | 안 됨(한 번 답한 뒤에만) | 아니오 | 보조로 유지. C1이 실패할 때 쓰는 마지막 값 |
| C3. 데스크톱 `get_usage` relay(지금 방식) | 됨 | 예 | 폐기 후보. 에이전트가 근거를 옮김 |
| C4. 백그라운드 `claude -p`로 `/usage` 실행 | 됨 | 예(에이전트 실행) | 거절. 비싸고 변수 다수 |
| Codex: `codex app-server`의 사용량 읽기(이미 `probe-native`) | 됨 | 아니오 | 유지. 이미 코드가 직접 읽는 길 |
| Antigravity `agy usage --json` | 미확인(OV170-181) | 아니오 | 별도 확인 |

C1의 사실(공개 자료 기준, 공식 문서 없음):

- 요청: 머리글 `Authorization: Bearer <Claude Code OAuth 접근 토큰>`, `anthropic-beta: oauth-2025-04-20`
- 토큰 위치: Windows·Linux `~/.claude/.credentials.json`, macOS 키체인 항목 `Claude Code-credentials`
- 답: `five_hour`·`seven_day`의 `utilization`(0–100 사용 비율)과 `resets_at`, 그리고 `seven_day_opus`·`seven_day_sonnet`·`extra_usage`(없으면 null)
- 좌석제가 아닌 Enterprise는 값이 없다는 보고가 있음(anthropics/claude-code#34348)

### 3.2 C1의 위험과 대책

| 위험 | 대책(모두 코드) |
| --- | --- |
| 공식 문서가 없는 주소라 변경 가능성 존재 | 엄격한 형식 검사, 모르는 형식이면 `unknown` + 상태 줄 값으로 대체. 고정 시험 자료. 형식 판 기록 |
| 토큰 만료 | Hive는 토큰을 읽기만 하고 갱신 안 함. 401이면 `unknown`. 다음에 Claude Code가 갱신하면 다시 됨 |
| 토큰 노출 | 메모리에서만 사용. 기록·로그·결과 JSON 어디에도 미기록. 시험으로 고정 |
| 지나친 호출 | 결과를 짧게(예: 60초) 저장해 재사용. 자동 작업 시작 때와 감시기 주기에만 호출 |
| 네트워크 끊김·느림 | 훅 안의 호출은 1–2초 제한, 넘으면 모름(통과). 지연도 방해 요인 |
| 비용(돈) | 없음. 모델 호출이 아니고 구독 로그인으로 읽기만 함(4절 D1) |
| 약관 위험(계정 제재) | 3.2.2. 유지관리자가 CodexBar 선례를 근거로 수용(4절 D3). Hive는 CodexBar보다 좁게 씀 |
| 데스크톱 앱의 토큰 갱신 여부 미확인 | 이 PC의 `~/.claude/.credentials.json`은 2026-12-20 21:11에 마지막으로 쓰임(검토 시점 약 16시간 전, 파일 날짜만 봄). 데스크톱 앱이 이 파일을 갱신하지 않으면 C1은 401로 늘 모름이 됨. 다른 계정의 토큰일 수도 있음. 구현 전 확인 필요 |
| macOS 키체인 | 훅에서 키체인을 읽으면 운영체제 허락 창 표시 가능. 훅에서는 읽지 않고 감시기에서만 읽는 방안 검토 |

### 3.2.2 약관 위험(독립 검토에서 발견, 2026-12-21 원문 확인)

[Claude Code 법률·준수 문서](https://code.claude.com/docs/en/legal-and-compliance) 원문:

- "OAuth authentication is intended exclusively for purchasers of Claude Free, Pro, Max, Ultra, Team, and Enterprise subscription plans and is designed to support ordinary use of Claude Code and other native Anthropic applications."
- "Anthropic does not permit third-party developers to offer Claude.ai login into their own applications, or to route requests through Free, Pro, Max, or Ultra plan credentials on behalf of their users."
- "Moreover, developers may not collect, store, or intermediate Claude.ai credentials or session tokens"
- "Anthropic reserves the right to take measures to enforce these restrictions and may do so without prior notice."

문서는 사용량 읽기나 사용자가 자기 PC에서 스스로 돌리는 도구를 직접 언급하지 않는 내용. 하지만 Hive는 다른 사용자에게 배포하는 제품이고, C1은 Hive가 Claude Code의 세션 토큰을 읽어 Anthropic에 요청을 보내는 방식. "intermediate ... session tokens"에 해당한다고 읽힐 가능성 존재. 유지관리자가 CodexBar 선례를 근거로 사용을 결정함(4절 D3).

공식이면서 코드만으로 되는 대안은 현재 없음. 상태 줄 `rate_limits`는 터미널 CLI 전용이고 첫 답 뒤에만 생성. 데스크톱의 공식 경로는 에이전트용 `get_usage`뿐.

### 3.2.1 주소가 바뀔 때를 위한 준비

목표: 바뀌어도 (1) 사용자 일은 하나도 안 막히고 (2) 바뀐 사실을 사용자보다 먼저 알고 (3) 새 바이너리 출시 없이 고칠 수 있게.

| 준비 | 하는 일 | 실행 장소 |
| --- | --- | --- |
| 원천 교체 지점(seam) | `UsageSource` 한 인터페이스 뒤에 C1, 상태 줄, Codex 어댑터. 나머지 코드는 공통 형식 `UsageReading`만 봄. 주소가 바뀌면 어댑터 하나만 고침 | 코드 |
| 주소 설명을 자료로 분리 | 방식(`https`)과 호스트(`api.anthropic.com`)는 바이너리에 고정. 토큰이 어디로 가는지를 원격 자료가 바꾸면 안 되기 때문. 서명된 원격 표(모델 표 게시 경로 `model-table-publish.yml`과 같은 방식)는 끄기 스위치, 경로, `anthropic-beta` 값, 필드 이름 대응만 포함 | 클라우드 |
| 매일 실제 호출 확인 | 유지관리자 PC에서 하루 한 번 실제로 불러 형식을 검사. 녹화 자료는 해석기를 고정할 뿐 변경을 알아내지 못하므로 이것이 진짜 변경 탐지기 | 이 PC |
| 실패 종류 구분 | 401(토큰 만료), 404·410(주소 사라짐), 형식 불일치, 네트워크 끊김을 따로 기록. 모두 `unknown` → 통과라 일은 차단 없음. `hive doctor`에 마지막 실패 종류와 날짜 표시 | 코드 |
| 녹화한 실제 답으로 시험 | 계정 정보를 지운 실제 답을 고정 자료로 두고 계약 시험. 필수 필드만 엄격, 모르는 새 필드는 무시. 해석기 고정용이며 변경 탐지는 못 함 | 클라우드 |
| 기준 클라이언트 감시 | 이 주소의 원본 사용자는 Claude Code 자신. 매일 도는 GitHub Actions가 새 `@anthropic-ai/claude-code` 패키지에서 주소 문자열과 `anthropic-beta` 값이 그대로인지 검사, 바뀌면 이슈 생성. 싸지만 약함: 글자만 보고 답 형식 변화는 탐지 불가 | 클라우드 |
| 현장 신호 | 사용자 PC에서 형식 불일치가 처음 나면 한 번만 알림(Discord 설정 시). 같은 실패의 반복 알림 없음 | 이 PC |
| 대체 경로 | C1 실패 → 상태 줄 마지막 값 → 모름(통과). relay 같은 에이전트 경로로의 복귀 없음 | 코드 |

### 3.3 "모름"을 줄이는 코드 규칙

- 5시간 창이 시작 전임을 서버가 **명시**하면(값이 null이거나 0) "남은 100%"로 확정. 키 자체가 없으면 형식 불일치(모름)로 처리. 그래야 형식 변화 탐지 가능
- 측정은 훅이 부를 때 코드가 직접 함(끌어오기). 에이전트가 밀어 넣는 방식 없앰
- 낡은 값 규칙: 마지막 값이 선을 넘었고 그 창의 `resets_at`이 아직 미래일 때만 그 값으로 멈춤. 초기화 시각이 지났으면 모름(통과). "N분" 같은 임의 시간 없음
- 내부 단위는 하나: `UsageReading`은 "남은 비율"만 씀(Claude의 사용 비율은 읽을 때 바꿈)
- 측정 원천·저장 위치는 하나로 합침. 쓰는 곳과 읽는 곳이 다른 지금 구조(2.3의 1번)를 없앰

### 3.4 고칠 것(4절 결정 뒤 시작)

나눠서 낸다. **급한 수정(0.17.0에 작은 수정으로)**: 1번, 7번, 4.1의 "모름이면 통과". **그다음**: 나머지.

1. 2.3의 결함 3개 수정과, 데스크톱 경로 전체를 실제로 거치는 시험
2. C1 측정기(Claude) 추가, 상태 줄은 보조로
3. 훅과 감시기가 같은 측정 함수를 쓰게 합침
4. relay·authorize 경로 정리(폐기 또는 C1 실패 때만 쓰는 보조로 축소)
5. 안내서·알려진 한계 표 갱신
6. "제공자 API 금지" 지침 원문(`crates/hive-cli/src/user_install.rs`의 사용자 지침 블록, 영어판 포함, 고정 시험 자료 `tests/fixtures/managed-blocks/` 영향 확인)을 고침. "구독 로그인으로 읽는 것 허용"처럼 넓게 쓰면 구독 토큰으로 모델을 부르는 것까지 허용으로 읽힐 수 있으므로 하나씩 명시: 허용은 읽기 전용 사용량 정보뿐, 모델 호출·토큰 갱신·토큰 저장·가짜 User-Agent는 금지. 같은 내용이 있는 `.agents/directives/02-architecture.md`, `05-security-safety.md`, `07-installed-usage-guard.md`도 함께(D3 결과 반영)
7. 4.1의 규칙 표를 시험으로 고정: 모름이면 통과, 잰 값이 선 안쪽이면 통과, 잰 값이 선을 넘었고 초기화 전이며 자동 작업일 때만 멈춤

## 4. 유지관리자 결정(2026-12-21)

- **D1. API 규칙의 뜻: 결정 완료.** "제공자 API 금지" 규칙의 대상은 돈이 드는 API 크레딧뿐. 사용자는 구독형 AI만 쓰고 API 크레딧에는 돈을 내지 않으려는 의도. C1은 모델을 부르지 않고 구독 로그인으로 읽기만 하므로 사용자와 모든 Hive 사용자에게 비용 0. 그래서 허용. 전역 Hive 지식 `provider-api-paid-credits-only`로 기록. 고칠 것: 지침 원문을 오해 없게 바꿈(3.4의 6번)
- **D2. 사용량 보호의 성격: 결정 완료.** 사용량 보호는 돕는 기능. 어떤 사용자의 일도 막으면 안 되고, 제한하는 기능으로 느껴져서도 안 되는 기능. 유지관리자 말: 막힐 때마다 끄고 싶어지는데, 이는 Hive 사용자에게도 자신에게도 원하지 않는 상태. 필요하면 처음부터 재작성. 전역 Hive 지식 `usage-guard-never-hinders`로 기록

- **D4. C1 금지: 결정됨(2026-12-21, D3를 뒤집음).** 위험이 있으면 Anthropic 규칙이 바뀌기 전까지 금지. 근거와 대안은 4.3. 전역 Hive 지식 `usage-guard-never-hinders`에 합쳐 기록, `provider-api-paid-credits-only`는 "돈이 안 들어도 약관 위험이 있으면 별도로 금지"로 고침. 3.1의 C1 행, 3.2·3.2.1의 C1 대책, 3.4의 2번, 4.1의 측정 원천 행, 4.2의 C1 근거는 이 결정으로 무효
- **D5. relay: 결정됨(2026-12-22), 축소해 남김.** 데스크톱 앱에서 토큰 없이 쓸 수 있는 원천이 relay뿐이라서. Agent SDK 사용량 신호도 검토했으나 거절: 배포 제품에서 구독 로그인 사용은 약관상 금지 쪽, 한 번 잴 때마다 모델 호출로 구독 사용량 소모, 지침 `02-architecture.md`(모델 프로세스 실행 금지)·`05-security-safety.md`(모델 제공자 SDK 금지)와 충돌. 범위는 4.3의 A4
- **D6. 잴 수 없는 환경의 자동 작업자: 결정됨(2026-12-23), 통과.** 플러그인 모드도 상태 줄도 값을 주지 못하는 Claude 환경(예: 오래된 Claude Code, `disableAllHooks`)에서 작업자 자리 예약과 `hive usage authorize`를 한 번 알린 뒤 통과. 작업자 수 상한은 그대로. 이유: 그 환경에는 숫자를 전달할 도구가 없어 풀 방법이 없음(D2). 구현: OV170-246
- **D7. `hard-cap`의 정지 기간: 결정됨(2026-12-23), 초기화까지.** 선을 넘은 값은 그 한도의 초기화 시각까지 유효하며 직접 시킨 일도 멈춤. 선 안쪽의 새 측정값이 들어오면 바로 해제. 이유: 사용자가 직접 고른 "모두 멈춤"의 보존. `auto`에서는 직접 시킨 일 통과 유지. 구현: #556
- **D3(무효, D4로 대체). C1 사용: 결정됨(2026-12-21), 기본으로 사용.** 유지관리자 판단: 같은 방식을 쓰는 CodexBar(steipete)가 매일 널리 쓰이고 지금까지 Anthropic의 제재가 알려진 바 없음. Hive는 claude.ai 토큰을 가로채지 않음(사용자 PC의 Claude Code가 이미 가진 토큰을 그 PC 안에서 읽기만 함). 그래서 CodexBar와 같은 방식으로 감
  - CodexBar 방식([docs/claude.md](https://github.com/steipete/CodexBar/blob/main/docs/claude.md)): `GET https://api.anthropic.com/api/oauth/usage`, 머리글 `Authorization: Bearer`·`anthropic-beta: oauth-2025-04-20`, 토큰 찾는 순서 `~/.claude/.credentials.json` → macOS 키체인 `Claude Code-credentials`, 키체인 허락 창은 기본 "사용자가 직접 할 때만"
  - Hive는 CodexBar보다 좁게: 토큰 갱신 안 함(CodexBar는 갱신함), 토큰 저장·복사 안 함, `claude-cli` 흉내 User-Agent 안 씀, claude.ai 쿠키·웹 주소 안 씀, `claude` CLI를 몰래 실행 안 함
  - 남는 확인(이 PC): 데스크톱 앱만 쓸 때 `~/.claude/.credentials.json`이 갱신되는지. 갱신되지 않아 401이 나면 "모름(통과)"으로 떨어질 뿐 일의 차단 없음. 그때 토큰 갱신을 Hive가 할지는 따로 결정

### 4.1 D2에 따른 재설계 규칙

| 규칙 | 지금 | 새로 |
| --- | --- | --- |
| 측정 못 함(`unknown`) | 자동 작업 멈춤 | **정지 없음.** 한 줄 알림만 |
| 측정 원천 | 상태 줄 기록 또는 에이전트 relay | 코드가 직접 C1 → 실패하면 상태 줄 마지막 값 → 그것도 없으면 모름(통과) |
| 멈추는 조건 | `unknown`, 120초 지난 값, 허가증 없음 등 여러 가지 | 단 하나: **실제로 잰 값**이 사용자가 정한 선을 넘었고, 그 창이 아직 초기화 전이며, 그 일이 **자동 작업**일 때 |
| 직접 시킨 일 | 이미 통과 | 그대로 늘 통과 |
| 멈출 때 | 거절하고 끝 | 숫자·초기화 시각·이어서 할 명령 한 개를 보여 주고, 초기화 뒤 자동 재개(OV170-111) |
| 끄기 | 세션 끄기가 실제로 무효 | 끄기 명령의 실제 적용 필수(시험으로 고정) |

### 4.2 relay를 대체 수단으로 남길지

결론: **남기지 않음(필수 경로에서 제거).** 이유:

- `unknown`이 통과가 되면 relay가 막아 주던 일도 소멸. relay에는 비용(에이전트 도구 호출)만 잔존
- relay는 근거를 에이전트가 옮기는 무른 근거. 대체 수단이라도 에이전트에게 "먼저 이것을 하라"는 짐을 다시 부과
- C1이 실패하는 경우(네트워크 끊김, 토큰 만료, 주소 변경)에는 상태 줄 마지막 값이라는 코드만의 대체 수단이 이미 존재
- 남기는 것: 상태 줄 기록(돈·에이전트 필요 없음, 이미 있음). `hive usage relay`·`authorize`의 허가증 경로는 폐기. 구현 때 다른 기능이 쓰는지 확인 뒤 제거

### 4.3 D4 근거와 C1 없는 대안(2026-12-21)

**약관 사례 조사.** 사용량 주소를 읽기만 하던 중 정지된 확인 사례는 없음. 다만 약관 글자는 요청 종류가 아닌 "어느 프로그램이 토큰을 쓰는가"로 금지 범위를 정함(구독 OAuth 토큰은 Claude Code·Claude.ai 전용, 그 밖 제품에서 쓰면 위반, 예고 없는 제재 가능). 읽기 전용 예외 문구 없음.

- CodexBar [#2366](https://github.com/steipete/CodexBar/issues/2366): 2026-07 정지 신고 1건, 신고자 스스로 "시간 겹침일 뿐 원인 증명 아님". 만든 사람이 "관련 없다고 봄"으로 종료 처리. 가장 자세한 후기(정지 뒤 이의 신청으로 복구)는 숨긴 Claude CLI `/usage` 실행(24시간에 약 214번, 매번 새 세션)을 의심. 이후 CodexBar는 숨긴 CLI 경로를 빼고 토큰 접근을 "주인이 허락한 통로로만" 바꾸는 중
- [aq.dev 위험 정리](https://aq.dev/guides/coding-harness-ban-risk/): 위험은 "로그인 증표가 지나는 길의 성질". Anthropic 앱 밖에서 구독 로그인 재사용을 위반 칸에 둠

**공식 문서로 확인한 원천(code.claude.com, 2026-12-21).**

| 원천 | 사용량 % | 초기화 시각 | 데스크톱 앱 | 판정 |
| --- | --- | --- | --- | --- |
| 상태 줄 입력 `rate_limits.five_hour/seven_day.used_percentage`, `resets_at` | 있음 | 있음 | 안 돌아감(이 PC: `statusLine` 설정이 있는데도 `~/.hive/runtime/usage-guard/tools/claude.json` 없음) | 터미널의 주 원천으로 유지. Pro·Max·Ultra에서만, 첫 응답 뒤에만 |
| 훅 입력 공통 필드 | 없음(`context_window`는 있으나 `rate_limits` 없음) | 없음 | 훅은 돎 | 지금은 사용 불가. 필드가 생기면 바로 읽게 미리 탐지(A2) |
| `StopFailure` 훅의 `error: rate_limit` | 없음(429 뒤에만) | 없음 | 돎 | 사후 신호뿐. 선택(A3) |
| OpenTelemetry | 토큰·비용만 | 없음 | — | 사용 불가 |
| 대화 기록 JSONL의 토큰 수 | 토큰만(이 PC 확인: 메시지별 `usage`는 있고 `rate_limit` 없음) | 없음 | 있음 | 거절: 문서가 "내부 형식, 판마다 바뀜"이라 함. 한도 모름이라 추정값뿐이고 추정으로는 멈추면 안 됨 |
| Agent SDK `RateLimitEvent` | 있음 | 있음 | — | 거절: Hive가 SDK로 세션을 띄워야 함(모델 프로세스 실행 금지 지침) |
| 숨긴 `claude` CLI `/usage` | 있음 | 있음 | — | 거절: CodexBar 정지 의심 경로 |
| 데스크톱 앱 도구 `get_usage`를 에이전트가 옮김(relay) | 있음 | 있음 | 됨 | 유일한 데스크톱 원천. 무른 근거(A4) |

**대안 묶음(추천 순).**

- **A1. 상태 줄 유지·정비(코드).** 터미널 Claude Code의 주 원천. 3.3의 낡은 값 규칙 적용: 선을 넘은 값은 시간이 지나도 그 창의 `resets_at` 전까지 유효(사용량은 창 안에서 줄지 않음). 그래서 "120초" 신선도 조건 불필요
- **A2. 훅 입력 `rate_limits` 미리 탐지(코드, 비용 거의 0).** 훅 입력에 상태 줄과 같은 `rate_limits`가 생기면 그대로 읽기. 없으면 무시. Anthropic에 기능 요청(훅 입력·데스크톱 상태 줄에 `rate_limits`)을 내는 것은 외부 게시라 유지관리자 승인 필요
- **A3. `StopFailure` `rate_limit` 기록(코드, 선택).** 실제로 한도에 걸리면 기록해 Hive 자동 반복이 바로 다시 띄우지 않게 함. 초기화 시각이 없어 다음 측정이나 정해진 재시도 간격까지만 유효. 낮은 가치
- **A4. relay 축소 유지(무른 근거). 결정됨(2026-12-22, D5): 축소해 남김.** 저장 위치를 훅이 읽는 곳 하나로 합침(결함 1 수정). 에이전트에게 매번 시키지 않고 Hive 자동 반복(autonomous loop·orchestrator)이 반복을 시작할 때만 한 번 읽어 옮김. 반복 한 번의 비용에 비해 도구 호출 한 번은 작은 비용. 안 옮겨도 측정 불명은 통과 처리라 작업 차단 0건. 반대 근거: 근거를 에이전트에게 맡기는 구조(1절 원칙과 충돌). OV170-245 뒤 변경: 플러그인 모드가 자동 측정하므로 요청 위치는 거부된 자리 예약 한 곳
- **A5. 정직한 알림.** 측정 원천이 없는 환경(OV170-245 뒤에는 모드도 상태 줄도 값을 주지 못하는 곳뿐)에서 auto 방식을 고르면 "이 화면에서는 사용량을 잴 수 없어 자동 작업을 멈추지 않음"을 설정 때와 첫 사용 때 한 번 알림

**추천.** 0.17.0: 결함 2·3 수정, "모름이면 통과", A1, A2, A5, 결함 1은 저장 위치 합치기로 수정. A4는 D5에 따라 0.17.0에 포함: relay 저장 위치를 훅이 읽는 곳으로 합치고, 에이전트에게 옮기라고 시키는 곳은 거부된 자리 예약 한 곳뿐(OV170-240에서 "반복 시작"에서 변경). `authorize` 허가증 경로는 "모름이면 통과" 뒤 쓸모가 없으므로 0.17.0 뒤 제거. A3과 Anthropic 기능 요청은 0.17.0 뒤.

## 5. "변수 많은 기능" 점검 방법(원칙 확인 뒤 실행)

### 5.1 찾는 것

- 무른 근거: 근거·안전선이 에이전트의 도구 호출, 지침 글, 프롬프트에 기댄 곳. 예: 에이전트가 값을 옮겨야 하는 명령, "에이전트가 X를 먼저 실행해야 함" 같은 지침, 결과 JSON을 에이전트가 해석해야 다음 단계가 정해지는 곳
- 코드에 박은 판단: 경우의 수가 열린 판단을 CLI가 혼자 하는 곳. 예: 사용자 파일 자동 합치기, 자동 이전, 충돌 자동 해결
- 끊긴 선: 쓰는 곳과 읽는 곳이 다른 상태 파일, 도움말엔 있는데 실행 안 되는 명령(2.3의 2번), "성공"인데 효과 없는 명령(2.3의 3번)

### 5.2 찾는 방법

- 정적: 명령 도움말 목록과 실제 연결 목록 비교, 상태 파일의 쓰기 경로와 읽기 경로 비교, 지침·Skill 글에서 "반드시 실행" 문장 목록
- 동적: 대표 경로를 실제로 실행

### 5.3 실행 장소 분류

| 분류 | 조건 | 예 |
| --- | --- | --- |
| 클라우드 가능 | 소스·시험·정적 비교만 필요 | 연결 목록 비교, 쓰기·읽기 경로 비교, 지침 문장 목록, 단위 시험 |
| 이 PC 필요 | 데스크톱 앱, 실제 로그인 토큰, 설치된 Hive, Windows 동작, Discord 실제 메시지 | C1 실제 호출, 데스크톱 훅 동작, `~/.hive` 상태 |
| 둘 다 | 클라우드에서 수정·시험, 이 PC에서 최종 확인 | 대부분의 수정 |

### 5.4 결과물

기능별: 위치, 무른 근거·코드에 박은 판단·끊긴 선, 근거, 수정안, 실행 장소. 이 문서의 6절에 표로 추가.

## 6. 점검 결과

(원칙과 D1·D2 결정 뒤 채움)
