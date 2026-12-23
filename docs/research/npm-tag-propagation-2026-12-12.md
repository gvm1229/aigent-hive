# npm 채널 태그 확인 실패 조사

## 요약

- 대상: `Publish npm distribution` 워크플로(`.github/workflows/release-publish.yml`)의 반복 실패
- 원인: npm 레지스트리의 태그 반영 지연보다 짧은 `Verify npm channel tags` 단계 대기(5초×12회, 약 1분)
- 영향: 게시 자체는 성공. 첫 실행만 실패, `recover_published_packages: true` 재실행으로 마무리
- 조치: `npm view --prefer-online`, 대기 10초×36회(패키지마다 최대 6분)

## 근거

| 버전 | 커밋 | 첫 실행 | 재실행 |
| --- | --- | --- | --- |
| `0.17.0-test.16` | `3c3ad52` | 태그 확인 실패 | 성공 |
| `0.17.0-test.17` | `8e79782` | 태그 확인 실패 | 성공 |
| `0.17.0-test.18` | `97c87b2` | 태그 확인 실패 | 성공 |

- 세 실패 모두 같은 오류: `@aigent-hive/darwin-arm64 test tag did not reach <버전>`. 목록 첫 패키지에서 대기 소진
- 패키지 6개 게시 로그는 모두 정상(`+ <패키지>@<버전>`)
- npm 레지스트리 응답: `cache-control: public, max-age=300`. `@aigent-hive/darwin-arm64` 정보의 `last-modified`가 게시 약 5분 뒤
- 원인 판단은 로그·응답 헤더 기반 추정. 레지스트리 내부 동작은 미확인

## 같은 날 다른 실패

- `0.17.0-test.18` 첫 실행(2026-12-10 15:02): `Resolve the exact successful channel candidate` 단계 실패
- 원인: `Release candidate` 실행(48569627222)의 첫 시도가 macOS arm64 작업 취소로 실패 상태일 때 게시 시작
- 후보 재시도 성공 뒤 해소. 워크플로 결함 아님

## 후속 확인

- 다음 npm 게시에서 첫 실행 통과 여부 확인
- 게시 로그의 npm 안내: 2FA 우회 토큰의 직접 게시 제한 예정. 게시 토큰 방식 점검 필요 가능
