# 0.17.0-test.8 설치 뒤 수정 (OV170-067)

- 기준일: 2026-12-02. 근거: 이 PC(Windows 11 Pro)의 `0.17.0-test.8` 설치 확인
- 이전 기록: [OV170-test6-fixes](OV170-test6-fixes.md)

## test.8 설치 확인

- 공개: 후보 run `46694575426`, 게시 run `46699253014`(종료 뒤 복구 run `46701572551` 성공), 공개 수용 run `46702234340`(Linux musl·Windows·macOS 통과). npm `test: 0.17.0-test.8`, `latest: 0.16.1`
- 설치 전 백업: `~/hive-backups/2026-12-02-pre-0.17.0-test.8/`(파일 837개, 목록 `2026-12-02-pre-0.17.0-test.8.sha256`, `sha256sum -c` 통과)
- 새 실패: `hive update --channel test --non-interactive --confirm` 종료 5, `hive.update-failed`. 진단 `antigravity host activation failed after user setup validation: Antigravity plugin state probe returned malformed structured output`. 사용량 감시기 `controller_state = unverified`, 실행 버전 없음
- 원인: 이 PC Antigravity CLI가 `1.5.21`로 올라가 `agy plugin list`가 사람용 글(`Installed plugins:` 목록)을 출력. 기계용 출력은 `agy plugin list --json`(설치된 플러그인 배열, 항목마다 `name`·`enabled`·`source`·`skills`). Hive가 읽는 형식은 1.2의 `{"imports":[...]}` 하나뿐

| 항목 | 내용 | PR |
| --- | --- | --- |
| OV170-067 | `plugin list` 출력이 기계용이 아니면 `plugin list --json`을 한 번 더 실행해 1.5 배열 형식으로 해석. 1.2 형식·`No imported plugins.`는 그대로 수용. 꺼진 플러그인은 구성 요소 없음으로 보아 다시 설치 대상. 호스트의 읽기 전용 상태 목록을 읽을 수 없는 경우(형식이 바뀐 출력)도 OV170-063처럼 그 호스트만 미확인으로 두고 나머지 갱신 완료 | 이 PR |

## 확인 범위

- 단위 시험: 1.5 배열 형식(켜짐·꺼짐·빈 배열), 사람용 출력 판별, 읽을 수 없는 출력의 건너뛰기 분류. `cargo test -p hive-cli --bin hive antigravity` 36개, `user_setup` 320개, `user_install` 162개 통과, clippy 통과(Windows 11 Pro)
- 실제 출력: 이 PC `agy plugin list --json` 출력 구조(이름·켜짐·출처·Skill 33개)를 시험 입력 모양으로 사용
- 미증명: 이 PC에서 수정본으로 `hive update` 끝까지 실행과 감시기 재시작은 다음 시험판 설치 뒤 확인
