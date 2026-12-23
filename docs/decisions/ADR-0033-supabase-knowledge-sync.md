# ADR-0033: Supabase 지식 동기화 선택지

- 상태: 채택(유지관리자 2026-12-24)
- 적용: 0.17.0
- 계획: [0.17.0 Supabase 지식 동기화](../plans/active/0.17.0-supabase-sync.md)

## 결정

1. 사용자가 고를 때만 켜지는 Supabase 동기화 추가. 기본값은 지금과 같은 이 PC 전용
2. 구조는 클라우드 동기화. 각 PC의 Markdown 정본과 SQLite 검색 색인 유지, Supabase는 여러 PC가 나눠 쓰는 사본
3. 벡터 색인은 항상 이 PC에만 보관
4. 올리는 범위는 SQLite 색인에 들어가는 지식 전부. 전역, 프로젝트 전용, 기밀 표시 지식 포함(유지관리자: "Everything that the SQLite DB already gets")
5. 연결 과정은 Hive가 진행. 사용자가 할 일은 Supabase 로그인과 올리기 전 확인

## SQLite를 바로 대체하지 않는 이유

- SQLite는 Markdown에서 다시 만드는 색인. 색인만 옮기면 정본은 한 PC에 남아 PC 사이 공유 불가
- 요청마다 실행되는 지식 조회가 인터넷 속도와 연결 상태에 의존
- FTS5 검색 순위와 벡터 결합 계산을 Postgres용으로 다시 만들고 검증할 부담

## 연결 방식

| 방식 | 판정 | 이유 |
| --- | --- | --- |
| Supabase 공식 CLI로 로그인·준비, 이후 Hive가 직접 동기화 | 채택 | 계정 토큰을 공식 CLI가 보관. Hive에 OAuth 앱 비밀값 불필요 |
| Hive 전용 OAuth 앱 | 제외 | 공식 예시가 client secret을 요구하고, 비밀값 없는 앱의 지원은 문서에 없음. 배포 프로그램에는 비밀값 보관 불가 |
| Supabase 공식 MCP | 제외 | 로그인 정보가 AI 앱에 있어 훅과 CLI에서 사용 불가. 동기화마다 모델 사용량 소비 |
| 사용자가 만든 토큰 붙여넣기 | 제외 | 사용자 단계 증가, 대화에 비밀값이 남을 위험 |

## 자격 증명 경계

- Supabase 계정 토큰: 공식 CLI 소유. Hive의 읽기·복사·저장 0건
- 지식 전용 프로젝트의 secret key 1개: Hive가 운영체제 자격 증명 저장소에 보관. 설정 파일·로그·명령 출력·대화 노출 0건
- secret key는 행 수준 보안을 우회하므로 다른 용도의 Supabase 프로젝트 사용 금지. Hive 전용 프로젝트만 사용
- [ADR-0018](ADR-0018-notion-wiki-backend.md)의 "token 저장 0건"은 폐기된 Notion 방식의 규칙. 이 결정은 위 key 1개만 허용

## 알려진 한계

- 종단간 암호화 없음. Supabase 프로젝트에 접근할 수 있는 사람은 기밀 표시 지식까지 열람 가능. 암호화는 PC마다 열쇠를 옮기는 단계가 필요해 첫 판에서 제외하고 올리기 전 화면에 고지
- 무료 요금제([공식 요금표](https://supabase.com/pricing), 2026-12-24 확인): 활성 프로젝트 2개, 프로젝트당 DB 500MB, 1주일 동안 사용이 없으면 일시 정지

## 근거

2026-12-24 확인: [OAuth 연동](https://supabase.com/docs/guides/integrations/build-a-supabase-oauth-integration) · [CLI 로그인](https://supabase.com/docs/reference/cli/supabase-login) · [API key](https://supabase.com/docs/guides/api/api-keys) · [MCP 범위 제한](https://supabase.com/docs/guides/integrations/build-a-supabase-oauth-integration/mcp-scoped-access)
