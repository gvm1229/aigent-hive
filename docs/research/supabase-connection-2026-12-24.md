# Supabase 연결 실제 시험

- 날짜와 환경: 2026-12-24, Windows 11, 공식 Supabase CLI 3.8.0(`npx`), 무료 요금제
- 대상: 시험 전용 프로젝트 `hive-sync-test`(서울), 가짜 자료만 사용. 시험 뒤 삭제하고 목록에서 확인
- 판정: 로그인 뒤 사람의 입력 없이 프로젝트 생성·표 설치·key 받기·동기화 가능. OV170-271 채택

## CLI 동작

| 확인 | 결과 |
| --- | --- |
| 에이전트의 `login` 실행 | 거부. 사용자 터미널에서 직접 실행하라는 안내 출력 |
| `orgs list`, `projects list` JSON 출력 | 성공. 조직의 요금제 정보는 없음 |
| 에이전트의 `projects create`, `db query` 쓰기 | `--yes` 없이는 `HostedMutationConsentRequiredError`로 거부, 변경 없음. 사용자 확인 뒤 `--yes`로 실행하라는 안내 |
| `projects create --yes` | 약 6초, 생성 요청부터 `ACTIVE_HEALTHY`까지 약 8초 |
| `projects api-keys --remote=<ref> --reveal` | 새 프로젝트에 publishable key와 secret key가 기본으로 1개씩 존재 |
| `db query --remote=<ref> --file <sql> --yes` | 표와 함수 설치 성공 |
| `db query --read-only` | 확인 없이 실행. 결과의 `rows`와 함께 신뢰하지 않는 자료 경고 포함 |
| `projects delete <ref> --yes` | 성공 |

## 통신과 권한

모두 `https://<ref>.supabase.co/rest/v1/rpc/`에 `apikey` 헤더만으로 호출.

| 확인 | 결과 |
| --- | --- |
| secret key로 올리기·내려받기 | 성공. 한 번 측정에서 92ms·64ms |
| 한글 내용 보존 | 성공 |
| 오래된 `base_version` | 그 항목만 `conflict`, 같은 요청의 다른 항목은 저장 |
| 삭제 표시 | 성공 |
| publishable key로 표·함수 접근 | 3건 모두 401 |
| 잘못된 secret key | 401 |
| 4개 동시 쓰기와 증분 읽기 | 300개 중 누락 0개 |
| 같은 파일 6개 동시 쓰기 | 1개 성공, 5개 `conflict` |
| 500개, 약 10MB 한 번에 올리기 | 성공 |

## 확인하지 못한 것

- 정지된 프로젝트의 응답과 다시 켜는 과정
- 무료 한도를 넘거나 유료인 조직의 생성 동작. CLI로는 요금제 구별 불가
- macOS와 Linux, 429 제한 응답, 여러 조직
- Hive 제품 코드. 시험은 임시 Python 스크립트로 실행
