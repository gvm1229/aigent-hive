# 0.17.0-test.6 설치 뒤 수정 (OV170-063)

- 기준일: 2026-12-01. 근거: 이 PC(Windows 11 Pro)의 `0.17.0-test.6` 설치 확인
- 이전 수정 목록: [OV170-test5-fixes](OV170-test5-fixes.md)

## test.6 설치 확인

- 공개: 후보 run `46546079759`, 게시 복구 run `46550605074`, 공개 수용 run `46551044889`(Linux·Windows·macOS 통과). npm `test: 0.17.0-test.6`, `latest: 0.16.1`
- OV170-062 확인: test.5에서 막았던 진행 기록(`setup recovery inputs changed`, 종료 3)이 이 PC에서 정리 확인
- 새 실패: `hive update` 종료 5. 진단: Codex 구조 상태 확인 `plugin list --json`이 `usage sensor timed out`으로 끝나 `codex host activation failed after user setup validation`. `codex plugin list`(`codex-cli 0.171.0`)가 출력 없이 2분 넘게 멈춤. 갱신 중 멈춘 사용량 감시기가 꺼진 상태 유지

| 항목 | 내용 | PR |
| --- | --- | --- |
| OV170-063 | 호스트 CLI 하나가 읽기 전용 상태 확인(버전·구조 상태 확인)에 시간 안에 답하지 않고 그 호스트에 열린 Hive 작업 기록이 없으면, 그 호스트만 건너뛰고 나머지 설정을 끝냄. 결과는 성공으로 두고 메시지에 미확인 호스트 1회 경고, `data.unverified_hosts`와 요약에 표시, 다음 행동으로 `hive update` 재실행 안내. 열린 작업 기록이 있거나 시간 초과가 아닌 실패는 이전처럼 롤백 뒤 실패 | [#148](https://github.com/gvm1229/aigent-hive/pull/148) |

## 확인 범위

- 단위 시험 3개(시간 초과 분류, 열린 작업 기록이 있을 때 건너뛰기 거부, 미확인 표시), `cargo test -p hive-cli -- user_setup`, clippy(Windows 11 Pro)
- 미증명: 실제 멈춘 Codex를 둔 이 PC의 갱신 완료와 감시기 재시작은 `0.17.0-test.7` 설치 뒤 확인. 실제 Codex가 필요한 확인은 [Codex 남은 확인](OV170-codex-pending.md)

## test.7 설치 확인

- 기준일: 2026-12-01. 공개: 후보 run `46579061290`, 게시 run `46583803303`(종료 6 뒤 복구 run `46584714234` 성공), 공개 수용 run `46585116720`(Linux musl·Windows·macOS 통과). npm `test: 0.17.0-test.7`, `latest: 0.16.1`
- 이 PC(Windows 11 Pro): `npm i -g aigent-hive@0.17.0-test.7` 뒤 `hive update --channel test --non-interactive --confirm --output json` 종료 0, `hive.user-update-complete`, 걸린 시간 2분 17초, 파일 변경 16개
- 사용량 감시기: `controller_state = running`, 실행·설정 버전 `0.17.0-test.7`, 하트비트 최신. test.6에서 꺼진 상태 해소
- `hive migration guide --from 0.17.0-test.6`: 0.17.0 구조 사용 중이라 이전 단계 없음
- 이번 실행에서는 Codex 구조 상태 확인이 시간 안에 응답해 `unverified_hosts` 없음. OV170-063의 건너뛰기 경로는 실제 멈춘 Codex로는 미실행이고 단위 시험으로만 증명. Codex가 다시 멈추는 날 같은 명령으로 확인
