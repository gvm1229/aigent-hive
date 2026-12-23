# 0.17.0-test.5 게시·설치 뒤 수정 (OV170-062)

- 기준일: 2026-12-01. 근거: `0.17.0-test.5` 공개 수용 시험 첫 실행(run `46522755966`)과 이 PC(Windows 11 Pro) 설치 확인
- 이전 수정 목록: [OV170-test4-fixes](OV170-test4-fixes.md)

| 항목 | 내용 | PR |
| --- | --- | --- |
| OV170-062 | test.4 갱신이 사용량 감시 확인 단계에서 멈추며 남긴 진행 기록을 test.5가 이어 가기(`setup recovery inputs changed`)도 버리기(`--discard-pending` 거부)도 못해 갱신 영구 차단. `hive update`가 다른 질문 목록에 묶인 적용 중·복구 가능 실패 기록을 이력에 복구 가능 실패로 남기고 지운 뒤 저장된 설정 그대로 새로 갱신 | [#146](https://github.com/gvm1229/aigent-hive/pull/146) |
| 시험 보정 | 공개 갱신 수용 시험이 0.17.0의 의도된 Discord 설정 이동(웹훅 칸 삭제, 채널 배치 기본값 추가)을 허용하도록 기대값 보정. 보정 뒤 세 OS 수용 통과(run `46529281526`) | [#145](https://github.com/gvm1229/aigent-hive/pull/145) |

## 확인 범위

- OV170-062: 단위 시험 `update_retires_progress_bound_to_an_earlier_question_catalog`, `cargo test -p hive-cli -- user_setup update` 371개, clippy 통과(Windows 11 Pro). GitHub CI(Linux·macOS·Windows) 통과 뒤 병합
- 미증명: 이 PC의 실제 막힌 진행 기록 정리는 `0.17.0-test.6` 설치 뒤 확인. 진행 기록 원본은 `~/hive-backups/2026-12-01-pre-0.17.0-test.5/`에 보관
