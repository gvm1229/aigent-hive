# 클라우드 동기화용 무료 DB 비교

- 날짜: 2026-12-24. 공식 문서 조사만 진행, 아래 새 후보의 실제 연결 시험 없음
- 기준: 지식 몇 MB, 사용자 한 명의 여러 PC, 비용 0원, 적은 설정 단계
- Hive에 필요한 양: 서비스와 관계없이 프로젝트 1개

| 서비스 | 무료 한도 | 미사용 때 정지 | 한도를 넘은 때 | 첫 유료 금액 | Hive 연결 |
| --- | --- | --- | --- | --- | --- |
| [Neon](https://neon.com/docs/introduction/plans) | 프로젝트 100개, 프로젝트당 1GB, 합계 20GB, 카드 불필요 | 없음 | 중단, 청구 없음 | 기본요금 없이 쓴 만큼 | Postgres. Supabase용 표 구조 재사용 가능, 드라이버 필요 |
| [Cloudflare D1](https://developers.cloudflare.com/d1/platform/pricing/) | DB 10개, DB당 500MB, 합계 5GB | 문서에 없음 | 중단, 청구 없음 | DB 쪽은 포함량을 넘은 만큼. Workers 유료 기본요금 미확인 | SQLite, HTTPS API. 첫 토큰은 화면에서 직접 생성, 권한은 계정의 D1 전체 |
| [Turso](https://turso.tech/pricing) | DB 100개, 5GB, 카드 불필요 | 문서에 없음 | 초과 요금을 켜기 전에는 중단으로 보이나 문서가 오래됐을 가능성 | 월 $4.99 | SQLite, HTTPS API. Windows는 WSL 안내만 확인. Supabase에 인수 |
| [Firestore](https://firebase.google.com/pricing) | 1GiB, 하루 쓰기 2만 회, 결제 수단 불필요 | 문서에 없음 | 중단으로 추정 | 사용량 요금 | HTTPS API. 인증 설정 단계 증가 |
| [Prisma Postgres](https://www.prisma.io/pricing) | DB 50개, 2GB, 월 20만 회, 카드 불필요 | 문서에 없음 | 중단 | 월 $10 | Postgres 드라이버 필요 |
| [GitHub 비공개 저장소](https://docs.github.com/en/get-started/learning-about-github/githubs-plans) | 저장소 수 제한 없음 | 문서에 없음 | 호출 제한 때 대기 | 해당 없음 | DB 아님. Markdown에 적합, 쓰기 횟수 제한 있음 |
| Supabase | 켜진 프로젝트 2개, 500MB | 1주일 | 기능 제한, 청구 없음 | 월 $25 | [시험 통과](supabase-connection-2026-12-24.md) |
| MongoDB Atlas | 프로젝트당 1개, 0.5GB | 30일 | 속도 제한, 용량 초과 동작 미확인 | 월 $8부터 | [시험 통과](mongodb-atlas-connection-2026-12-24.md), 별도 프로그램 필요 |

제외: CockroachDB는 30일 체험만 확인, Xata는 요금 정보 없음, PlanetScale은 무료 요금제 확인 안 됨.

## 의견

- 1순위 추가 후보: Neon. 정지가 없고 무료 프로젝트가 많으며 청구 대신 중단
- 확인할 가정: Windows의 `neon` CLI, 에이전트 환경의 동작, 아시아 지역, DB 하나로 제한한 역할, Rust 드라이버의 크기, 멈춘 계산 자원이 다시 켜지는 시간
