# OV170 test.11 게시와 이 PC 실제 확인

- 기준일: 2026-12-03, 실행 장소: local(Windows 11, Claude Code), 설치: 0.17.0-test.11 후보와 같은 제품 지문의 공개판
- 대상: [OV170-075](OV170-075.md)(답이 없을 때 동작 설정), [OV170-005](OV170-005.md)(실제 미응답 경로)

## 게시 전 실제 PC 시험

- 영수증 `docs/releases/local-client/0.17.0-test.11.json`: 제품 지문 `sha256:bc2dd883…99dc`, Claude·Codex·Antigravity 모두 통과, 새 설치·test.10에서 갱신·사용량 감시기·새 Claude 세션 확인 통과
- 실제 설치 갱신: 유지관리자 승인 뒤 후보로 `hive update` 성공, 감시기 test.11. 백업 `~/hive-backups/2026-12-03-pre-candidate-0.17.0-test.11b/`(1202개 확인)
- 실제 봇 미응답 시험(일회용 사용자 루트, 직접 승인, 기다리는 시간 60초): 결과는 [OV170-075](OV170-075.md) 실제 PC 확인 줄. 일시 정지 알림에 AI 에이전트 세션 안내 줄을 더한 수정(PR #169) 뒤 같은 시험을 다시 실행하고 봇 API로 메시지 본문을 읽어 확인
- OV170-005의 남은 미확인 항목(실제 미응답 경로)은 이 시험으로 확인

## 공개

- 후보 run `47092068526`, 게시 run `47095877018`(npm 처리 지연으로 실패) 뒤 6개 꾸러미가 모두 보인 다음 복구 run `47097106668` 성공. npm `test: 0.17.0-test.11`, `latest: 0.16.1`
- 공개 수용 run `47097655716`: Linux musl x64·Windows x64·macOS arm64 모두 통과
- 이 PC 설치: `npm i -g aigent-hive@0.17.0-test.11` 뒤 `hive update` 성공(바뀐 파일 없음). `hive --version`은 `v0.17.0-test #11`, 감시기 실행 판 test.11, 최근 신호 정상
- 기억 부패 기준선: 전역 test.11로 OV170-076 S1 벤치마크 실행, 결과는 S1 PR(#171)에 저장
- 미확인 범위: 실제 사용자 설정의 답변자 등록(일회용 루트에서만 등록), macOS 실제 PC, Codex 실제 모델 호출
