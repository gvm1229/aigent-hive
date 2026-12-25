# MongoDB Atlas 연결 실제 시험

- 날짜와 환경: 2026-12-24, Windows 11, 공식 Atlas CLI 1.60.3, Rust `mongodb` 3.11.0 동기 API
- 대상: 시험 전용 프로젝트 `hive-sync-test`와 무료(M0) cluster, 서울(AWS), 가짜 자료만 사용. 시험 뒤 삭제하고 목록에서 확인
- 판정: transaction과 동기화 구조 사용 가능. OV170-277 채택, 드라이버는 선택 설치로 분리

## CLI 동작

| 확인 | 결과 |
| --- | --- |
| 사용자가 로그인한 뒤 에이전트의 읽기·생성·삭제 | 성공. 생성 때 추가 확인 요구 없음 |
| `clusters create`의 기본 등급 | 도움말 기준 `FLEX`(유료). `--tier M0`를 빠뜨리면 비용 발생 |
| 프로젝트·M0 cluster 생성부터 사용 가능까지 | 약 18초 |
| 만든 뒤 `clusters describe`의 등급 | `instanceSize: M0` 확인 가능 |
| `dbusers create --role readWrite@hive_knowledge` | 성공 |
| `accessLists create --currentIp` | 실패: 공인 IP를 찾지 못함. IP를 직접 적으면 성공 |
| 로그인 유지 시간 | 약 12시간([공식 문서](https://www.mongodb.com/docs/atlas/cli/current/connect-atlas-cli/)) |

## 통신과 권한

| 확인 | 결과 |
| --- | --- |
| IP 등록 전 접속 | 90초 동안 접속 실패. 오류 문구는 출력 전 시험 종료로 미확인 |
| IP 등록 뒤 첫 접속, TLS | 약 0.45초, TLS 사용 |
| 무료 cluster의 transaction 올리기 | 성공. 한 번 측정에서 164ms |
| 내려받기와 한글 보존 | 성공, 37ms |
| 오래된 `base_version` | 그 항목만 충돌, 다른 항목은 저장 |
| 허용된 DB 밖에 쓰기, 틀린 비밀번호 | 모두 거부 |
| 4개 동시 쓰기와 증분 읽기 | 300개 중 누락 0개. 재시도 143회, 약 25.5초 |
| 같은 파일 6개 동시 쓰기 | 1개 성공, 5개 충돌 |
| 시험 프로그램 크기 | 드라이버 포함 약 12.7MB, 빈 프로그램 약 0.13MB |

## 확인하지 못한 것

- IP 미등록 때의 정확한 오류 구별, 정지된 cluster, 무료 한도를 넘은 때의 동작
- macOS와 Linux, Hive 제품 코드. 시험은 임시 Rust 프로그램으로 실행
