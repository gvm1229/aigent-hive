# ADR-0033: 클라우드 지식 동기화 선택지

- 상태: 채택(유지관리자 2026-12-24)
- 적용: 0.17.0
- 계획: [0.17.0 클라우드 지식 동기화](../plans/active/0.17.0-cloud-sync.md)

## 결정

1. 사용자가 고를 때만 켜지는 클라우드 동기화 추가. 선택지는 Neon, MongoDB Atlas, Supabase 순서이며 기본값은 지금과 같은 이 PC 전용. 실제 시험을 통과한 Neon을 권장으로 표시
2. 구조는 클라우드 동기화. 각 PC의 Markdown 정본과 SQLite 검색 색인 유지, 클라우드는 여러 PC가 나눠 쓰는 사본
3. 벡터 색인은 항상 이 PC에만 보관
4. 올리는 범위는 SQLite 색인에 들어가는 지식 전부. 전역, 프로젝트 전용, 기밀 표시 지식 포함(유지관리자: "Everything that the SQLite DB already gets")
5. 연결 과정은 Hive가 진행. 사용자가 할 일은 로그인과 만들기·올리기 전 확인
6. 선택 기준은 무료 요금제, 간편한 설정, Claude·Codex·Antigravity의 공식 연결 지원. 후보별 근거: [무료 DB 비교](../research/cloud-database-options-2026-12-24.md)
7. 첫 설정 질문은 `다른 컴퓨터에서 Hive를 쓰고 있나요?`. DB 유무 대신 사용자가 확실히 아는 사실을 묻고, DB는 로그인 뒤 Hive가 확인. PC마다 별도 접속 권한 사용
8. 다른 컴퓨터를 연결할 때 Hive 설정도 함께 맞춤. 바뀔 항목을 보여 주고 확인받은 뒤 적용. 경로, 설치한 앱, 비밀값은 컴퓨터마다 유지
9. 업그레이드한 모든 사용자에게 클라우드 보관 여부를 한 번 질문. 컴퓨터를 한 대만 쓰는 사용자도 포함. 답이 없거나 거절하면 지금 그대로

## 표시 순서

Hive는 DB 하나만 쓰므로 DB 하나의 무료 한도와 설정의 편함을 먼저 비교(유지관리자 2026-12-24: 무료 한도가 넉넉한 쪽 우선, Supabase는 마지막).

| 순서 | 서비스 | 이유 |
| --- | --- | --- |
| 1 | Neon | DB 하나에 1GB, 미사용 정지 없음, 설정이 가장 쉬움. 무료 프로젝트 100개, 합계 20GB |
| 2 | MongoDB Atlas | 무료 프로젝트는 조직당 250개로 가장 많음. DB 하나는 0.5GB, 30일 미사용 때 정지, IP 등록 필요 |
| 3 | Supabase | 무료 프로젝트 2개, 1주일 미사용 때 정지, 유료는 월 $25부터 |

## 제외한 서비스

| 서비스 | 이유 |
| --- | --- |
| Cloudflare D1 | 세 앱의 공식 목록에 모두 있음. 토큰을 웹에서 직접 만들어야 하고 권한이 계정의 D1 전체 |
| Turso | Supabase에 인수. Windows는 WSL 안내만 확인 |

## SQLite를 바로 대체하지 않는 이유

- SQLite는 Markdown에서 다시 만드는 색인. 색인만 옮기면 정본은 한 PC에 남아 PC 사이 공유 불가
- 요청마다 실행되는 지식 조회가 인터넷 속도와 연결 상태에 의존
- FTS5 검색 순위와 벡터 결합 계산을 Postgres용으로 다시 만들고 검증할 부담

## 연결 방식

| 방식 | 판정 | 이유 |
| --- | --- | --- |
| 각 제공자의 공식 CLI로 로그인·준비, 이후 Hive가 직접 동기화 | 채택 | 계정 토큰을 공식 CLI가 보관. Hive에 OAuth 앱 비밀값 불필요 |
| Hive 전용 OAuth 앱 | 제외 | 공식 예시가 client secret을 요구하고, 비밀값 없는 앱의 지원은 문서에 없음. 배포 프로그램에는 비밀값 보관 불가 |
| 제공자의 공식 MCP | 제외 | 로그인 정보가 AI 앱에 있어 훅과 CLI에서 사용 불가. 동기화마다 모델 사용량 소비 |
| 사용자가 만든 토큰 붙여넣기 | 제외 | 사용자 단계 증가, 대화에 비밀값이 남을 위험 |

## 자격 증명 경계

- 계정 토큰: 공식 CLI 소유. Hive의 읽기·복사·저장 0건
- 지식 전용 프로젝트의 secret key 1개: Hive가 운영체제 자격 증명 저장소에 보관. 설정 파일·로그·명령 출력·대화 노출 0건
- secret key는 행 수준 보안을 우회하므로 다른 용도의 Supabase 프로젝트 사용 금지. Hive 전용 프로젝트만 사용
- MongoDB: 전용 DB만 읽고 쓰는 PC 전용 사용자의 접속 문자열 1개를 같은 방식으로 보관
- Neon: 동기화 함수만 실행할 수 있는 PC 전용 역할의 접속 문자열 1개를 같은 방식으로 보관
- [ADR-0018](ADR-0018-notion-wiki-backend.md)의 "token 저장 0건"은 폐기된 Notion 방식의 규칙. 이 결정은 고른 제공자의 접속 정보 1개만 허용

## 알려진 한계

- 종단간 암호화 없음. 클라우드 프로젝트에 접근할 수 있는 사람은 기밀 표시 지식까지 열람 가능. 암호화는 PC마다 열쇠를 옮기는 단계가 필요해 첫 판에서 제외하고 올리기 전 화면에 고지
- 무료 요금제([공식 요금표](https://supabase.com/pricing), 2026-12-24 확인): 활성 프로젝트 2개, 프로젝트당 DB 500MB, 1주일 동안 사용이 없으면 일시 정지
- MongoDB: 장소를 옮기면 새 IP 등록 필요, 약 12.5MB의 선택 설치 프로그램 필요
- Neon: Postgres 드라이버로 실행 파일 약 2.9MB 증가, 한국에서 가장 가까운 지역은 싱가포르. Antigravity 공식 목록에는 없고 Neon이 제공하는 설치 명령으로 연결

## 근거

[Neon 실제 시험](../research/neon-connection-2026-12-24.md), [MongoDB 실제 시험](../research/mongodb-atlas-connection-2026-12-24.md), [Supabase 실제 시험](../research/supabase-connection-2026-12-24.md) 통과. 비용 원칙은 [ADR-0034](ADR-0034-never-spend-user-money.md).

2026-12-24 확인: [OAuth 연동](https://supabase.com/docs/guides/integrations/build-a-supabase-oauth-integration) · [CLI 로그인](https://supabase.com/docs/reference/cli/supabase-login) · [API key](https://supabase.com/docs/guides/api/api-keys) · [MCP 범위 제한](https://supabase.com/docs/guides/integrations/build-a-supabase-oauth-integration/mcp-scoped-access) · [Neon 요금제](https://neon.com/docs/introduction/plans) · [Neon의 앱 연결](https://neon.com/docs/ai/connect-mcp-clients-to-neon) · [Antigravity 목록](https://antigravity.google/docs/marketplace/)
