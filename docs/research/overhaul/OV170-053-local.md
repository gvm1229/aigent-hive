# OV170-053 local 인계 — 사용량 보호 발동 시 창 부재와 Discord 수신 확인

- 작성: 2026-11-30 cloud 세션. 필요 조건: 이 기능을 담은 0.17.0 시험판, Codex 데스크톱 앱과 중간 중단 감시를 켠 이 Windows PC, Hive Discord 봇 하나(웹후크 없음)와 알림 채널
- 금지: `claude -p`, 공급자 API 호출, 봇 토큰의 채팅·문서·로그 기록, 사용자 대신 승인(`--confirm` 지문, `hive update` 확인 질문)
- 기능 설명: [OV170-053](OV170-053.md)

## 준비

1. `hive --version`으로 시험판 버전 확인. 이전 판이면 사용자가 `hive update --channel test` 실행·확인
2. 예약 작업 교체 확인: PowerShell에서 `Get-ScheduledTask -TaskName 'AigentHive-UsageMonitor-*' | Select-Object -ExpandProperty Actions | Format-List Execute,Arguments`
   - `Execute`가 `C:\Windows\System32\conhost.exe`, `Arguments`가 `--headless "…\hive-0.17.0-….exe" usage monitor run --user-root "…" --output json`이면 통과
   - `powershell.exe`가 남아 있으면 실패. `hive usage monitor status --user-root $HOME --output json`의 `upgrade` 기록 첨부
3. 로그아웃 뒤 다시 로그인하거나 `Start-ScheduledTask`로 작업 시작. 검은 콘솔 창·Windows Terminal 창이 잠깐이라도 보이면 실패(화면 녹화 권장)
4. Discord 연결: 봇 하나 준비(Developer Portal → New Application → Bot → Reset Token, OAuth2 URL 범위 `bot`·권한 View Channel·Send Messages·Add Reactions·Read Message History로 서버 초대). 사용자가 직접 고정 이름의 사용자 환경 변수 `HIVE_DISCORD_BOT_TOKEN`에 토큰 저장. 그 뒤 `hive setup --scope user --section notifications`에서 Discord 알림 켜기, 채널 배치 선택("모든 Hive Discord 메시지를 한 채널로" 또는 "메시지 종류마다 채널 고르기"). 봇이 볼 수 있는 채널이 `#이름 (서버)` 목록으로 나옴. 유지관리자 예: 기본 채널 `#sessions` 선택, 사용량 보호 알림에서 `#usage-guard` 선택, 나머지 세 종류는 "기본 채널" 그대로, 요약 `usage-guard alerts → #usage-guard`·`everything else → #sessions` 확인(변수 이름 질문 없음, ID 직접 입력 없음). 목록이 안 나오면 한 줄 안내 뒤 채널 ID 입력. `hive discord test --category usage-guard`로 사용량 보호 알림이 가는 채널 확인. `hive discord bot-check`로 형식만 확인. 토큰 값의 에이전트 읽기·출력 금지
5. 새 환경 변수를 예약 작업이 읽도록 로그아웃·로그인 한 번

## 발동 확인

1. Discord 연결 상태에서 보호 발동: 사용 중인 대화의 한도보다 높은 임시 하한(예: 남은 사용량보다 5%p 높은 값)을 사용자가 설정에서 지정하고 Codex에서 긴 작업 시작
2. 기대 결과
   - 작업 중단 요청, Codex 앱 유지
   - 어떤 창·콘솔·알림 배너도 없음
   - Discord에 `Aigent Hive 사용량 보호` 알림 1개(중단 요청), 결과가 나오면 결과 알림 1개. 내용: 이유(하한), 한도와 남은 사용량·하한, 중단 확인 결과, 감지 시각, 재개 방법, 설정 언어
3. 같은 사건에서 알림이 더 오지 않는지 1분 관찰
4. 임시 하한을 원래 값으로 되돌림
5. Discord 미설정 확인: `HIVE_DISCORD_BOT_TOKEN`을 잠시 지우거나 Discord 사용량 알림을 끄고(알림 선택 `popup_enabled`는 켠 상태) 1–3 반복
   - 창 없음
   - `hive usage monitor status --user-root $HOME --output json`의 `data.usage_guard_notice.undelivered.outcome`이 `not-configured`
   - 다음 Claude Code 또는 Codex 세션 시작(`.hive/`가 있는 프로젝트)에서 "Discord 사용량 알림이 설정되지 않아" 한 줄
6. Discord 설정 복원

## 결과 기록

- 통과하면 [OV170-053](OV170-053.md)에 날짜·Windows·Codex 버전·화면 녹화 위치를 적고 계획 항목을 `complete`로
- 실패하면 `agent-owned`로 되돌리고 예약 작업 정보·상태 JSON(봇 토큰 제외)·화면 첨부
