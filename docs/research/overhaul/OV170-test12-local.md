# OV170 test.12 게시와 이 PC 실제 확인

- 기준일: 2026-12-04, 실행 장소: local(Windows 11, Claude Code), 설치: 0.17.0-test.12 후보와 같은 제품 지문의 공개판
- 대상: [OV170-076](OV170-076.md) 첫 묶음 S1–S4b(바뀐 사실 교체, 기록 지침, 한국어 조사·어미, 자동 주입 관련도 기준)

## 게시 전 실제 PC 시험

- 영수증 `docs/releases/local-client/0.17.0-test.12.json`: 제품 지문 `sha256:61d1b9f7…1426`, Claude·Codex·Antigravity 모두 통과, 새 설치·test.11에서 갱신·사용량 감시기 통과
- 새 Claude 세션 확인: Skill 33개, 요청마다의 Hive 자동 조회 결과 표시, 새 기록 지침 적용 확인
- 실제 설치 갱신: 후보로 `hive update` 성공. 백업 `~/hive-backups/2026-12-04-pre-candidate-0.17.0-test.12/`
- 실제 저장소 확인: 한국어 글꼴 질문은 Pretendard 사실 3개만 자동 주입, 무관한 요청은 0개. 영어 질문과 "폰트" 질문은 0개(낱말 겹침 부족, S7 별칭 대상)

## 공개

- 후보 run `47234682866` 성공. 첫 게시 run `47236485291`은 후보 완료 전 시작해 실패(GitHub 502로 대기 중단). 복구 run `47240225031`은 6개 꾸러미를 모두 올렸으나 npm 처리 지연으로 확인 단계 실패. 6개가 모두 보인 뒤 복구 run `47241244478` 성공
- npm `test: 0.17.0-test.12`, `latest: 0.16.1`
- 공개 수용 run `47241989555`: Linux musl x64·Windows x64·macOS arm64 모두 통과. 게시 전에 시작된 run `47240300159`는 실패로 무효
- 이 PC 설치: `npm i -g aigent-hive@0.17.0-test.12` 성공. `hive --version`은 `v0.17.0-test #12`, `hive doctor` 정상. 사용자 플러그인 파일은 게시 전 후보 갱신에서 이미 같은 제품 지문으로 바뀌어 재갱신 생략
- 미확인 범위: macOS 실제 PC, Codex 실제 모델 호출, 동의어·영어 질문의 자동 주입(S7 범위)
