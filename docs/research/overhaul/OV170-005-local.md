# OV170-005 local 인계 — 실제 Discord 봇과 반응 수신 확인

- 작성: 2026-11-30 cloud 세션. 근거: [OV170-005](OV170-005.md)
- 필요 조건: 이 기능을 담은 0.17.0 시험판 또는 `scripts/dev-install.sh --sandbox` 개발 빌드, Discord 계정과 시험용 서버
- 금지: 에이전트의 토큰 값 읽기·출력·파일 저장, 채팅에 토큰 붙여넣기, `claude -p`, 전역 `~/.claude`·`~/.codex` 직접 수정

## 단계

1. 사용자: [Discord 개발자 포털](https://discord.com/developers/applications)에서 새 애플리케이션과 봇 생성. 특권 Gateway Intent 불필요(Hive의 gateway·메시지 내용 사용 없음)
2. 사용자: OAuth2 URL 생성기에서 범위 `bot`, 권한 `View Channel`·`Send Messages`·`Add Reactions`·`Read Message History`만 선택. `Manage Messages`는 불필요(봇은 자기 메시지만 수정, 남의 반응 삭제 없음). 시험 서버에 초대
3. 사용자: Discord 설정 → 고급 → 개발자 모드 켜기. 시험 채널 ID와 자기 사용자 ID 복사(봇 ID 제외)
4. 사용자: 봇 토큰을 직접 환경 변수로 설정. 예: PowerShell `$env:HIVE_DISCORD_BOT_TOKEN = Read-Host -MaskInput`, bash·zsh `read -rs HIVE_DISCORD_BOT_TOKEN && export HIVE_DISCORD_BOT_TOKEN`. 같은 터미널에서 호스트 실행. 셸 기록·프로젝트 파일 기록 금지
5. 형식 확인: `hive discord bot-check --token-env HIVE_DISCORD_BOT_TOKEN` → `token-shaped`, 출력에 토큰 없음 확인
6. `tests/work/ov170-005/`에 `.hive/`가 있는 시험 프로젝트 준비. `goal.md`와 `scorecard.json` 작성. `scorecard.json`에 결정 지점 `publish`(옵션 없음)·`palette`(`"options":["warm","cool","mono"]`)와 아래 블록 추가

   ```json
   "decision_channel": {
     "bot_token_env": "HIVE_DISCORD_BOT_TOKEN",
     "channel_id": "<채널 ID>",
     "allowed_user_ids": ["<내 사용자 ID>"],
     "timeout_seconds": 300,
     "on_timeout": "independent-work"
   }
   ```

7. 두 루프 시작: `hive loop start --goal goal.md --scorecard scorecard.json --loop alpha --target .`, 같은 명령으로 `--loop beta`
8. 동시 요청: `hive loop ask --loop alpha --decision publish --target .`, `hive loop ask --loop beta --decision publish --target .`. 채널에 메시지 2개, 각 메시지에 봇이 미리 붙인 ✅·❌ 반응(✅ 먼저, 개수 1) 확인. `palette` 요청은 1️⃣·2️⃣·3️⃣와 번호별 목록
9. 무시 확인: 채널에 "✅"·"approve" 일반 메시지 입력, 다른 계정이 있으면 alpha 메시지에 ✅ 반응. 두 루프 `hive loop answer ... --decision publish` → 둘 다 `hive.loop-decision-waiting`
10. 응답: 내 계정으로 alpha 메시지의 미리 붙은 ✅ 반응 한 번 누르기, beta 메시지의 미리 붙은 ❌ 반응 한 번 누르기(이모지 검색 없음). 두 루프 `answer` → alpha `approve`, beta `reject`, 각 메시지가 결과 문구로 바뀜
11. 답 뒤 반응: alpha 메시지의 ❌ 누른 뒤 `answer` → `hive.loop-decision-final`, `discord_calls: 0`, 답 `approve` 유지
12. 미응답: alpha에서 `--decision palette` 요청 뒤 5분 이상 반응 없이 `answer` → `hive.loop-decision-timed-out`, 루프 계속, 메시지에 응답 없음 표시. `on_timeout`을 `pause`로 바꾼 새 루프에서 같은 확인 → 루프 `decision-unanswered` 정지
13. `overnight = "deny"`: 프로젝트 `.hive/roster.toml`에 `[providers.codex]`·`overnight = "deny"`. `hive loop status` 안내의 `overnight.codex`가 `deny`, Codex `continued` 사건 기록 거부, Codex 프로세스 실행 0건 확인
14. 정리: `.hive/loops/*/decisions/*.json`에 토큰 문자열 없음 확인(`grep -r` 결과 0건), 터미널 종료로 환경 변수 제거. 필요하면 포털에서 토큰 재발급

## 결과 기록

- 통과하면 [OV170-005](OV170-005.md)에 실제 확인 표(호스트·OS·명령·결과 코드) 추가, 계획 항목을 `complete`로
- 실패하면 `agent-owned`로 되돌리고 결과 JSON 첨부. 토큰과 사용자 ID는 가림
