# ADR-0033: 클라우드 지식 동기화 선택지

- 상태: 채택(유지관리자 2026-12-24)
- 적용: 0.17.0
- 계획: [0.17.0 클라우드 지식 동기화](../plans/active/0.17.0-cloud-sync.md)

## 결정

1. 사용자가 고를 때만 켜지는 클라우드 동기화 추가. 선택지는 Supabase(권장)와 MongoDB Atlas, 기본값은 지금과 같은 이 PC 전용. MongoDB는 같은 날 유지관리자 요청으로 추가
2. 구조는 클라우드 동기화. 각 PC의 Markdown 정본과 SQLite 검색 색인 유지, 클라우드는 여러 PC가 나눠 쓰는 사본
3. 벡터 색인은 항상 이 PC에만 보관
4. 올리는 범위는 SQLite 색인에 들어가는 지식 전부. 전역, 프로젝트 전용, 기밀 표시 지식 포함(유지관리자: "Everything that the SQLite DB already gets")
5. 연결 과정은 Hive가 진행. 사용자가 할 일은 자기 터미널에서의 로그인과 만들기·올리기 전 확인

## SQLite를 바로 대체하지 않는 이유

- SQLite는 Markdown에서 다시 만드는 색인. 색인만 옮기면 정본은 한 PC에 남아 PC 사이 공유 불가
- 요청마다 실행되는 지식 조회가 인터넷 속도와 연결 상태에 의존
- FTS5 검색 순위와 벡터 결합 계산을 Postgres용으로 다시 만들고 검증할 부담

## 연결 방식

| 방식 | 판정 | 이유 |
| --- | --- | --- |
| 각 제공자의 공식 CLI로 로그인·준비, 이후 Hive가 직접 동기화 | 채택 | 계정 토큰을 공식 CLI가 보관. Hive에 OAuth 앱 비밀값 불필요 |
| Hive 전용 OAuth 앱 | 제외 | 공식 예시가 client secret을 요구하고, 비밀값 없는 앱의 지원은 문서에 없음. 배포 프로그램에는 비밀값 보관 불가 |
| Supabase·MongoDB 공식 MCP | 제외 | 로그인 정보가 AI 앱에 있어 훅과 CLI에서 사용 불가. 동기화마다 모델 사용량 소비 |
| 사용자가 만든 토큰 붙여넣기 | 제외 | 사용자 단계 증가, 대화에 비밀값이 남을 위험 |

## 자격 증명 경계

- 계정 토큰: 공식 CLI 소유. Hive의 읽기·복사·저장 0건
- 지식 전용 프로젝트의 secret key 1개: Hive가 운영체제 자격 증명 저장소에 보관. 설정 파일·로그·명령 출력·대화 노출 0건
- secret key는 행 수준 보안을 우회하므로 다른 용도의 Supabase 프로젝트 사용 금지. Hive 전용 프로젝트만 사용
- MongoDB: 전용 DB 하나만 읽고 쓰는 DB 사용자의 접속 문자열 1개를 같은 방식으로 보관
- [ADR-0018](ADR-0018-notion-wiki-backend.md)의 "token 저장 0건"은 폐기된 Notion 방식의 규칙. 이 결정은 고른 제공자의 접속 정보 1개만 허용

## 알려진 한계

- 종단간 암호화 없음. 클라우드 프로젝트에 접근할 수 있는 사람은 기밀 표시 지식까지 열람 가능. 암호화는 PC마다 열쇠를 옮기는 단계가 필요해 첫 판에서 제외하고 올리기 전 화면에 고지
- 무료 요금제([공식 요금표](https://supabase.com/pricing), 2026-12-24 확인): 활성 프로젝트 2개, 프로젝트당 DB 500MB, 1주일 동안 사용이 없으면 일시 정지
- MongoDB: 등록한 IP에서만 접속 가능해 장소를 옮기면 동기화 중단 가능. HTTPS 자료 API 종료로 약 12.5MB의 드라이버가 필요. 고른 사용자만 받는 별도 프로그램으로 제공. [무료 한도](https://www.mongodb.com/docs/atlas/reference/free-shared-limitations/)는 0.5GB, 30일 동안 연결이 없으면 일시 정지. 이 제약 때문에 Supabase를 권장으로 표시

## 근거

[Supabase 실제 시험](../research/supabase-connection-2026-12-24.md) 과 [MongoDB 실제 시험](../research/mongodb-atlas-connection-2026-12-24.md) 통과. 비용 원칙은 [ADR-0034](ADR-0034-never-spend-user-money.md).

2026-12-24 확인: [OAuth 연동](https://supabase.com/docs/guides/integrations/build-a-supabase-oauth-integration) · [CLI 로그인](https://supabase.com/docs/reference/cli/supabase-login) · [API key](https://supabase.com/docs/guides/api/api-keys) · [MCP 범위 제한](https://supabase.com/docs/guides/integrations/build-a-supabase-oauth-integration/mcp-scoped-access) · [MongoDB MCP](https://www.mongodb.com/docs/mcp-server/overview/) · [자료 API 종료](https://www.mongodb.com/docs/atlas/app-services/data-api/) · [IP 등록](https://www.mongodb.com/docs/atlas/security/ip-access-list/)
