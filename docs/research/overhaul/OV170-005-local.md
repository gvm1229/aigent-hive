# OV170-005 local 인계 — 실제 Discord 봇과 반응 수신 확인

- 작성: 2026-11-30 cloud 세션. 근거: [OV170-005](OV170-005.md)
- 필요 조건: 이 기능을 담은 0.17.0 시험판 또는 `scripts/dev-install.sh --sandbox` 개발 빌드, Discord 계정과 시험용 서버
- 금지: 에이전트의 토큰 값 읽기·출력·파일 저장, 채팅에 토큰 붙여넣기, `claude -p`, 전역 `~/.claude`·`~/.codex` 직접 수정

## 단계

1. 사용자: [Discord 개발자 포털](https://discord.com/developers/applications)에서 새 애플리케이션과 봇 생성. 특권 Gateway Intent 불필요(Hive의 gateway·메시지 내용 사용 없음)
2. 사용자: OAuth2 URL 생성기에서 범위 `bot`, 권한 `View Channel`·`Send Messages`·`Add Reactions`·`Read Message History`만 선택. `Manage Messages`는 불필요(봇은 자기 메시지만 수정, 남의 반응 삭제 없음). 시험 서버에 초대
3. 사용자: Discord 설정 → 고급 → 개발자 모드 켜기, 채널 우클릭 → 채널 ID 복사(목록이 안 나올 때만 필요). 사용자 ID 직접 복사는 불필요: 설정의 "결정 질문에 답할 사람" 단계에서 "반응으로 등록" 선택 또는 설정 뒤 `hive discord register` 실행, 봇 메시지의 ✅ 누르기, 화면에 나온 ID가 내 ID인지 확인. 채널 배치는 사용자 선택: 4단계 토큰 설정 뒤 `hive setup --scope user --section notifications`에서 "모든 Hive Discord 메시지를 한 채널로" 또는 "메시지 종류마다 채널 고르기" 선택. 봇이 볼 수 있는 채널이 `#이름 (서버)` 목록으로 나오므로 기본 채널을 번호로 고르고, 따로 받으려면 `decision` 종류에서 그 채널 선택(나머지는 "기본 채널" 그대로). 저장 전 요약 화면 확인. 목록이 안 나오면(토큰 없음·연결 실패·채널 없음) 한 줄 안내 뒤 채널 ID 입력
4. 사용자: 봇 토큰을 직접 환경 변수로 설정. 예: PowerShell `$env:HIVE_DISCORD_BOT_TOKEN = Read-Host -MaskInput`, bash·zsh `read -rs HIVE_DISCORD_BOT_TOKEN && export HIVE_DISCORD_BOT_TOKEN`. 같은 터미널에서 호스트 실행. 셸 기록·프로젝트 파일 기록 금지
5. 형식 확인: `hive discord bot-check` → `token-shaped`, 출력에 토큰 없음 확인. 변수 이름은 고정(`HIVE_DISCORD_BOT_TOKEN`), 선택 없음
6. `tests/work/ov170-005/`에 `.hive/`가 있는 시험 프로젝트 준비. `goal.md`와 `scorecard.json` 작성. `scorecard.json`에 결정 지점 `publish`(옵션 없음)·`palette`(`"options":["warm","cool","mono"]`)와 아래 블록 추가. `channel_id`는 선택: 넣으면 이 루프의 결정 질문은 그 채널, 빼면 저장한 `decision` 경로(따로 정한 채널, 없으면 기본 채널). `hive discord test --category decision`으로 경로 확인. `allowed_user_ids`도 선택: 빼면 `hive discord register`로 저장한 사람, 넣으면 그 목록 우선. 어디에도 없으면 `hive.loop-decision-users-not-configured`, Discord 호출 0건

   ```json
   "decision_channel": {
     "channel_id": "<채널 ID>",
     "allowed_user_ids": ["<내 사용자 ID>"],
     "timeout_seconds": 300,
     "on_timeout": "independent-work"
   }
   ```

7. 기본 경로 확인: `channel_id`를 뺀 scorecard로 시작한 루프의 `hive loop ask` 결과 `data.decision.channel_id`가 저장한 `decision` 경로와 같은지 확인. Discord 채널을 하나도 저장하지 않으면 `hive.loop-decision-channel-not-configured`, `discord_calls: 0`
8. 두 루프 시작: `hive loop start --goal goal.md --scorecard scorecard.json --loop alpha --target .`, 같은 명령으로 `--loop beta`
9. 동시 요청: `hive loop ask --loop alpha --decision publish --target .`, `hive loop ask --loop beta --decision publish --target .`. 채널에 메시지 2개, 각 메시지에 봇이 미리 붙인 ✅·❌ 반응(✅ 먼저, 개수 1) 확인. `palette` 요청은 1️⃣·2️⃣·3️⃣와 번호별 목록
10. 무시 확인: 채널에 "✅"·"approve" 일반 메시지 입력, 다른 계정이 있으면 alpha 메시지에 ✅ 반응. 두 루프 `hive loop answer ... --decision publish` → 둘 다 `hive.loop-decision-waiting`
11. 응답: 내 계정으로 alpha 메시지의 미리 붙은 ✅ 반응 한 번 누르기, beta 메시지의 미리 붙은 ❌ 반응 한 번 누르기(이모지 검색 없음). 두 루프 `answer` → alpha `approve`, beta `reject`, 각 메시지가 결과 문구로 바뀜
12. 답 뒤 반응: alpha 메시지의 ❌ 누른 뒤 `answer` → `hive.loop-decision-final`, `discord_calls: 0`, 답 `approve` 유지
13. 미응답: alpha에서 `--decision palette` 요청 뒤 5분 이상 반응 없이 `answer` → `hive.loop-decision-timed-out`, 루프 계속, 메시지에 응답 없음 표시. `on_timeout`을 `pause`로 바꾼 새 루프에서 같은 확인 → 루프 `decision-unanswered` 정지
14. `autonomous_loop = "deny"`: 프로젝트 `.hive/roster.toml`에 `[providers.codex]`·`autonomous_loop = "deny"`. `hive loop status` 안내의 `autonomous_loop.codex`가 `deny`, Codex `continued` 사건 기록 거부, Codex 프로세스 실행 0건 확인
15. 정리: `.hive/loops/*/decisions/*.json`에 토큰 문자열 없음 확인(`grep -r` 결과 0건), 터미널 종료로 환경 변수 제거. 필요하면 포털에서 토큰 재발급

## 결과 기록

- 통과하면 [OV170-005](OV170-005.md)에 실제 확인 표(호스트·OS·명령·결과 코드) 추가, 계획 항목을 `complete`로
- 실패하면 `agent-owned`로 되돌리고 결과 JSON 첨부. 토큰과 사용자 ID는 가림
