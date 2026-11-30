# 0.17.0-test.4 이 PC 확인 뒤 수정 (OV170-054–061)

- 기준일: 2026-11-30. 근거: [OV170-local-test4](OV170-local-test4.md)의 실패·유지관리자 결정(선택형 질문 답)
- 모든 항목: Windows 11 Pro에서 단위·계약 시험, GitHub CI(Linux·macOS·Windows) 통과 뒤 `develop` 병합. 실제 설치 확인은 `0.17.0-test.5` 이 PC 재확인 대상

| 항목 | 내용 | PR |
| --- | --- | --- |
| OV170-054 | 사용량 관측은 정상이고 Codex 앱 제어 연결만 없을 때 `hive update`를 경고 1회와 함께 성공 처리. `usage monitor enable`은 엄격 유지 | [#135](https://github.com/gvm1229/aigent-hive/pull/135) |
| OV170-055 | Antigravity 1.2.17 콜백의 모르는 묶음 무시, 1970 초기화·남은 비율 1인 묶음은 사용 안 함으로 제외, 실제 콜백 고정물 시험 | [#134](https://github.com/gvm1229/aigent-hive/pull/134), [#136](https://github.com/gvm1229/aigent-hive/pull/136) |
| OV170-056 | 0.16.1 실행 파일로 갱신할 때도 `hive migration guide --from 0.16.1` 안내 표시(`data.message`) | [#139](https://github.com/gvm1229/aigent-hive/pull/139) |
| OV170-057 | 등록 목록 재구성에서 git 연결 작업트리 제외, `hive-source.json` 폴더를 작업 폴더 규칙의 프로젝트로 판별 | [#137](https://github.com/gvm1229/aigent-hive/pull/137) |
| OV170-058 | 사용자 결정 질문을 선택형으로 묻는 규칙(`autonomous-workflow` 규칙 5, 세 호스트 사용자 지침) | [#138](https://github.com/gvm1229/aigent-hive/pull/138) |
| OV170-059 | 미등록 `.hive/` 프로젝트의 첫 프로젝트 지식 기록 때 자동 등록 | [#140](https://github.com/gvm1229/aigent-hive/pull/140) |
| OV170-060 | Discord를 봇 하나와 고정 토큰 이름 `HIVE_DISCORD_BOT_TOKEN`으로 통일, 웹훅 제거, 채널 ID 설정 | [#141](https://github.com/gvm1229/aigent-hive/pull/141) |
| OV170-061 | Discord 채널 배치를 사용자가 선택: 한 채널 또는 종류별 채널, 봇 목록에서 채널 이름으로 고르기, 저장 전 요약 | [#143](https://github.com/gvm1229/aigent-hive/pull/143) |

## 미증명 범위

- 실제 설치본 동작(test.5 설치 뒤 이 PC 재확인), 실제 Discord 전송(OV170-005·053), Codex 실제 세션(주간 사용량 초기화 2026-12-15 뒤)
- Codex 앱의 새 제어 통로 조사(OV170-054 후속, Codex 재개 뒤)
