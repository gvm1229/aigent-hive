# OV170 test.13 게시와 이 PC 실제 확인

- 기준일: 2026-12-05, 실행 장소: local(Windows 11, Claude Code), 설치: 0.17.0-test.13 후보와 같은 제품 지문의 공개판
- 대상: [OV170-076](OV170-076.md) 2차 S5–S9, S15, S16, S18–S20과 유지관리자 결정 31·32. 단계별 PR은 [1·2차 완료 기록](OV170-076-phase12.md)

## 게시 전 실제 PC 시험

- 영수증 `docs/releases/local-client/0.17.0-test.13.json`: 제품 지문 `sha256:fe85298c…59c7`, Claude·Codex·Antigravity 모두 통과, 새 설치·이전 설치에서 갱신·사용량 감시기 통과
- 실제 설치 백업: `~/hive-backups/2026-12-05-pre-candidate-0.17.0-test.13/`. 복사본 파일 수 확인(config 48, install 4, knowledge 863, marketplaces 319, state 2)
- 실제 설치 갱신: 후보로 `hive update` 성공(`hive.update-complete`, 호스트 3개)
- Claude 세션 확인: Skill 33개, 요청마다의 Hive 자동 조회 결과 표시, 질문 직전 규칙 상기 훅(S16) 출력, 사용자 지침의 선택형 질문 고정 규칙 문구 확인
- 세션 확인의 한계: 원격 제어로 새 세션을 열 수 없어, 갱신 뒤 재개하고 지침 파일을 다시 읽은 기존 세션(`local_d5a8ee55`)으로 확인. 갱신 뒤 처음부터 새로 연 세션은 아님. 영수증 `claude_session.note`에는 재개한 기존 세션이라는 한계를 기록(훅 출력·고정 규칙 문구 확인은 이 문서에만 기록)

## 공개

- 후보 run `47412724693` 성공
- 첫 게시 run `47417555229` 실패: 꾸러미 6개는 모두 올라갔지만, 올린 뒤 확인에서 `@aigent-hive/darwin-arm64`의 `test` 꼬리표가 약 1분 안에 보이지 않아 중단(exit 6)
- 복구 run `47418569509` 실패(E403): 첫 run이 올린 꾸러미가 npm에 늦게 보여 같은 판 재게시 거부
- 6개가 모두 보인 뒤 복구 run `47419234471` 성공
- GitHub 시험판 `v0.17.0-test.13`(`ece0c4cb`), npm `test: 0.17.0-test.13`, `latest: 0.16.1`, 꾸러미 6개 모두 게시
- 공개 수용 run `47419967443`: Linux musl x64·Windows x64·macOS arm64 모두 통과
- 이 PC 설치: `npm i -g aigent-hive@0.17.0-test.13` 성공. `hive --version`은 `v0.17.0-test #13`, `hive doctor` 정상. PATH의 `hive`로 `hive knowledge rule-reminder` 출력이 "선택지를 주는 질문(고정 규칙)"으로 시작함을 확인

## 미확인 범위

- macOS 실제 PC(공개 수용 시험의 macOS arm64 실행만 통과)
- Codex 실제 모델 호출
- 갱신 뒤 처음부터 새로 연 Claude 세션
- 실제 PC 확인 대기: 질문 직전 상기 문구가 대기 중인 질문보다 먼저 전달되는지(182-2), Claude Code `autoMemoryEnabled:false`가 실제로 자동 메모리를 끄는지(184-c)
