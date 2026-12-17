# OV170 test.10 게시와 이 PC 실제 확인

- 기준일: 2026-12-03, 실행 장소: local(Windows 11, Claude Code), 설치: 0.17.0-test.10 후보와 같은 제품 지문의 공개판
- 대상: [OV170-074](OV170-074.md)(반응 등록·메시지 구분선), [OV170-005](OV170-005.md)(Discord 결정 수신 local 단계)

## 게시 전 실제 PC 시험

- 영수증 `docs/releases/local-client/0.17.0-test.10.json`: 제품 지문 `sha256:f007cc51…7f7d`, Claude·Codex·Antigravity 모두 통과, 새 설치·test.9에서 갱신·사용량 감시기·새 Claude 세션 확인 통과
- 실제 설치 갱신: 유지관리자 승인 뒤 후보로 `hive update` 성공(파일 변경 7개, 미확인 호스트 없음, 감시기 test.10). 백업 `~/hive-backups/2026-12-03-pre-candidate-0.17.0-test.10/`(1196개 확인)
- 첫 실제 설치 갱신 시도는 `no authenticated direct or npm install owner was found`로 거부. 원인은 후보 꾸러미 `package.json` 누락(이를 만드는 명령이 안전 검사로 막힘). 파일을 만든 뒤 성공. 제품 문제 아님

## 실제 Discord 확인(일회용 사용자 루트)

- 설정 적용: 저장한 Discord 답(나눔 배치, 기본·종류별 채널)을 일회용 루트에 적용
- `hive discord register`: 첫 실행은 600초 안에 새 메시지 반응이 없어 `hive.discord-register-timed-out`(유지관리자가 메시지를 늦게 확인). 두 번째 실행에서 유지관리자의 ✅로 `hive.discord-user-registered`, 사용자 ID 저장, Eileithyia 안내 표시
- 결정 수신: 허용 사용자 목록을 뺀 scorecard로 루프 alpha·beta 시작. 두 `ask` 모두 저장한 사용자 ID 사용, 봇의 ✅·❌ 미리 부착. 유지관리자가 alpha에 ✅, beta에 ❌. `answer` 결과 alpha `approve`, beta `reject`, 각 결정 기록에 응답자 ID. 다시 `answer` → `hive.loop-decision-final`, Discord 호출 0건
- 메시지 구분선: 유지관리자가 Discord 화면에서 모든 메시지 맨 앞 굵은 구분선 확인
- `autonomous_loop = "deny"`: 프로젝트 `.hive/roster.toml`의 `[providers.codex]` 거부 뒤 `hive loop status`의 `autonomous_loop.codex`가 `deny`, Codex 작업 봉투 준비 없음, 실행 프로세스 0건
- 토큰: 결정 기록에 토큰 문자열 없음
- 미확인: 실제 미응답 경로. `palette` 질문은 제한 시간 300초를 넘긴 뒤 확인했으나 그 사이 유지관리자가 2️⃣를 눌러 `cool`로 답이 됨. 미응답·일시 정지 경로는 가짜 Discord 시험으로만 확인

## 공개

- 후보 run `46975995933`, 게시 run `46980321836`(npm 처리 지연으로 실패) 뒤 6개 꾸러미가 모두 보인 다음 복구 run `46984161766` 성공. npm `test: 0.17.0-test.10`, `latest: 0.16.1`
- 공개 수용 run `46984731458`: Linux musl x64·Windows x64·macOS arm64 모두 통과
- 이 PC 설치: `npm i -g aigent-hive@0.17.0-test.10` 뒤 `hive update` 성공(바뀐 파일 없음, 미확인 호스트 없음). 감시기는 `~/.hive/runtime`의 test.10 사본에서 실행, 최근 신호 정상
- 미확인 범위: 실제 사용자 설정의 답변자 등록(일회용 루트에서만 등록), macOS 실제 PC, Codex 실제 모델 호출
