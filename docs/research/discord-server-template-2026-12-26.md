# Discord 서버 템플릿 조사

> 조사일: 2026-12-26
> 용도: [서버 템플릿 설계](../plans/discord-server-template-design.md)의 근거
> 방법: Discord 공식 문서와 도움말 읽기, 저장소 코드 읽기. 실제 서버·봇·토큰 사용 0회

## 쉬운 요약

- 서버 템플릿: 한 서버의 채널 구성을 사진처럼 찍어 새 서버를 만드는 Discord 기능
- 복사 확인: 채널, 묶음(카테고리), 역할, 권한. 채널 설명도 사진 자료 안에 존재
- 자동 갱신 없음: 원본을 고친 뒤 "동기화"를 눌러야 링크의 내용이 변경. 이미 만든 서버의 변경은 문서에 언급 없음
- 봇·메시지·웹훅: 공식 문서에 복사 여부 언급 없음. 버려도 되는 시험 서버에서 확인 필요
- 주의: 템플릿 정보에 만든 사람의 Discord 계정과 원본 서버 번호 포함

## 공식 문서에서 확인한 사실

모든 문서의 확인일은 2026-12-26. API 문서는 화면에 날짜 표시 없음(`표시 없음`).

| 번호 | 사실 | 출처(제목, 문서 날짜) |
| --- | --- | --- |
| F1 | 묶음, 채널, 역할, 권한을 복제. 포럼·공지·스테이지 채널은 제외 | [Server Templates](https://support.discord.com/hc/en-us/articles/360041033511-Server-Templates), 수정 2026-12-11 |
| F2 | 만들기에는 서버 소유자 또는 "Manage Server" 권한 필요. 만들면 공유 링크 생성 | F1의 문서 |
| F3 | 원본 변경은 자동 반영 없음. "Sync Template"을 눌러야 반영 | F1의 문서 |
| F4 | 템플릿을 지우면 링크 사용 불가 | F1의 문서 |
| F5 | 템플릿 자료(`serialized_source_guild`)의 예시에 채널의 `topic`, `permission_overwrites`, 역할의 `permissions`, 서버의 알림·언어 설정 포함 | [Guild Template Resource](https://docs.discord.com/developers/resources/guild-template.md), 표시 없음(원본 파일의 마지막 변경 2026-03-09) |
| F6 | 템플릿 자료에 만든 사람(`creator_id`, `creator`)과 원본 서버 번호(`source_guild_id`) 포함. 코드로 조회하는 항목에는 필요한 권한 표시 없음 | F5의 문서 |
| F7 | 템플릿 이름 1–100자, 설명 0–120자. 원본과 어긋나면 `is_dirty` 표시 | F5의 문서 |
| F8 | 앱(봇)의 서버 만들기 종료. 사용자가 직접 서버 생성 필요 | [Change Log](https://docs.discord.com/developers/change-log.md), 2025-04-15 공지와 이후 "Guild Create Deprecation" |
| F9 | 채널 설명(`topic`)은 글 채널에서 0–1024자, 채널 정보에 포함 | [Channels Resource](https://docs.discord.com/developers/resources/channel.md), 표시 없음 |
| F10 | 봇이 볼 수 없는 채널은 서버 채널 목록에서 통째로 생략 | [Guild Resource](https://docs.discord.com/developers/resources/guild.md), 표시 없음 |
| F11 | 봇이 들어간 서버 목록은 `GET /users/@me/guilds`로 조회 | [Users Resource](https://docs.discord.com/developers/resources/user.md), 표시 없음 |
| F12 | 채널을 고치거나 만드는 데 `MANAGE_CHANNELS` 권한 필요 | F9·F10의 문서 |
| F13 | 권한 값: `ADD_REACTIONS` 64, `VIEW_CHANNEL` 1024, `SEND_MESSAGES` 2048, `READ_MESSAGE_HISTORY` 65536 | [Permissions](https://docs.discord.com/developers/topics/permissions.md), 표시 없음 |
| F14 | 봇 초대 주소의 `permissions` 값으로 권한 지정. `Public Bot`을 끄면 만든 사람만 봇 초대 가능 | [OAuth2](https://docs.discord.com/developers/topics/oauth2.md), 표시 없음 |
| F15 | 반응 달기에는 `READ_MESSAGE_HISTORY` 필요, 그 이모지의 첫 반응이면 `ADD_REACTIONS`도 필요 | [Messages Resource](https://docs.discord.com/developers/resources/message.md), 표시 없음 |
| F16 | 메시지 글은 쓴 쪽만 수정 가능. 글은 최대 2000자 | F15의 문서 |
| F17 | `allowed_mentions`의 `parse`를 빈 목록으로 보내면 모든 호출 알림 차단. 수정할 때 이 값을 빼면 기본값으로 다시 계산 | F15의 문서 |
| F18 | 메시지 내용 권한(`MESSAGE_CONTENT`)은 Gateway와 일반 API 응답 모두에 적용. 없으면 글 내용이 빈 값 | [Gateway](https://docs.discord.com/developers/events/gateway.md), 표시 없음 |
| F19 | 예외: 봇 자신의 글, 봇과의 개인 대화, 봇을 `@`로 부른 글, 봇 메시지에 알림을 켠 답장은 권한 없이도 내용 제공 | [You Might Not Need a Privileged Intent](https://docs.discord.com/developers/gateway/you-might-not-need-a-privileged-intent.md), 표시 없음 |
| F20 | 메시지 내용 권한은 개발자 화면에서 켜기. 앱 사용자가 10,000명을 넘으면 Discord 심사 필요 | F18의 문서 |
| F21 | `/명령`은 메시지 내용 권한 불필요. 대신 상시 연결(Gateway) 또는 공개 인터넷 주소 필요 | [Receiving and Responding to Interactions](https://docs.discord.com/developers/interactions/receiving-and-responding.md), 표시 없음 |

## 문서에 없어 시험 서버가 필요한 것

버려도 되는 시험 서버 1개와 시험용 봇 1개로 확인. 0.17.1 시작 승인 뒤 단계 0에서 실행.

| 번호 | 확인할 것 | 설계에 주는 영향 |
| --- | --- | --- |
| G1 | 새 서버의 채널 설명에 꼬리표가, 채널 이름에 이모지가 글자 그대로 남는지. F5는 사진 자료에 있다는 근거까지만 제공 | 채널 찾기 방식 전체 |
| G2 | 봇, 웹훅, 메시지, 고정 글, 이모지, 봇 역할의 복사 여부 | 안내 글을 채널 설명에 둘지, 봇 초대 안내의 순서 |
| G3 | 채널을 나누지 않은 기본 권한에서 새 서버에 초대한 봇이 세 채널을 모두 보는지 | 권한 안내 |
| G4 | 휴대폰 앱에서도 템플릿 링크로 서버를 만들 수 있는지 | 안내 글 |
| G5 | 템플릿 링크의 미리보기 화면에 보이는 것(만든 사람 이름, 원본 서버 이름) | 원본 서버를 둘 계정 |
| G6 | 원본 서버를 지웠을 때 링크의 동작 | 원본 서버 보관 규칙 |

공식이 아닌 근거: Discord 커뮤니티 글 한 건은 메시지와 봇이 복사되지 않는다고 설명([글](https://support.discord.com/hc/en-us/community/posts/360060396131-Allow-option-to-copy-messages-and-bots-in-server-templates), 검색 결과로만 확인). 근거로 쓰지 않고 G2에서 확인.

## 저장소에서 본 것

기준: `develop` 8fa8ee6f3.

| 부분 | 위치 | 지금 동작 | 재사용 |
| --- | --- | --- | --- |
| 메시지 종류 5개 | `crates/hive-cli/src/user_setup.rs` `DiscordCategory` | `usage-monitor`, `loop`, `decision`, `mediation`, `orchestrator` | 그대로 |
| 저장된 채널 | 같은 파일 `DiscordNoticePreferences` | `layout`, `default_channel_id`, `category_channels`. 모르는 칸은 오류(`deny_unknown_fields`) | 그대로. 새 칸은 갱신 계약 필요 |
| 채널 정하기 | 같은 파일 `channel_for` | 자기 채널이 없으면 기본 채널 | 유지. OV170-373이 현황판 순서 추가 중 |
| 보낼 곳 모음 | `crates/hive-cli/src/discord.rs` `DiscordRoutes`, `saved_routes` | 종류마다 채널 하나 계산 | 그대로 |
| 서버·채널 목록 | `crates/hive-cli/src/discord/channels.rs` `list_channels_with` | 서버 10개, 채널 50개까지. 이름만 읽고 `topic`은 버림 | 확장. 꼬리표 검색은 50개 제한 전에 필요 |
| 설정 화면 | `user_setup/setup_engine/discord_channels.rs` `ask_block`, `review` | 채널 이름으로 고르기, 요약 화면, 뒤로 가기 | 확장 |
| 답할 사람 등록 | `setup_engine/discord_decision_user.rs`, `crates/hive-cli/src/discord/register.rs` | 봇 메시지의 ✅를 처음 누른 사람 저장 | 그대로 |
| 빠른 설정 | `setup_engine/interactive.rs` `selected_question` | Discord 질문 없음 | 새 화면 하나 추가 |
| 사용량 알림 | `usage_control.rs`, `usage_tools/notice.rs` | `usage-monitor` 채널 | 그대로 |
| 디스크 부족 알림 | `disk_space.rs` | `usage-monitor` 채널 | 기준 파일에 함께 기록 |
| 루프 알림 | `autonomous_loop.rs` | `loop` 채널 | 그대로 |
| 결정 질문 | `autonomous_loop/decision.rs` `request_channel` | 루프 점수표의 채널, 없으면 `decision` 채널 | 그대로 |
| 중재 알림 | `msg/decide.rs` | `mediation` 채널. 답은 이 컴퓨터의 명령으로만 | 그대로 |
| 현황판 | `session/slot_dashboard.rs`, `discord/dashboard.rs` | 메시지 하나를 계속 수정 | 그대로 |
| 시험 메시지 | `discord.rs` `resolve_test_channel` | 종류를 골라 저장된 채널로 전송 | 그대로 |
| 호출 알림 차단 | `discord.rs`, `discord/bot.rs` | 모든 전송에서 `allowed_mentions.parse`가 빈 목록 | 그대로 |
| 컴퓨터 간 설정 공유 | `knowledge/cloud/settings.rs` | 채널 연결을 함께 이동 | 새 칸을 목록에 추가 |

- 지금 다섯 종류 밖의 메시지는 0개. "그 밖의 메시지"는 앞으로 생길 종류와 자기 채널을 정하지 않은 종류에만 해당
- 봇은 상시 연결 없이 필요할 때만 일반 API 호출. 채널에 쓴 글의 읽기 기능 없음
- Codex 세션을 Discord 글로 이어 가는 기능은 채택하지 않기로 결정된 상태([OV170-192](overhaul/OV170-192.md)). Claude는 Anthropic의 공식 Discord 플러그인 담당

### 옛 사용량 기능의 이름

- 저장된 종류 이름과 질문 이름: `crates/hive-core/src/usage_name_migration.rs`가 읽을 때 `usage-monitor`로 변경
- 나머지: 옛 버전의 고정 자료(`harness/project-bases`, `harness/user-bases`), 옛 설치 파일 정리, 옛 명령 안내. 새 템플릿과 무관
- Discord 채널의 이름: Hive의 저장·비교 대상 아님. 채널 이름을 바꿔도 지금 연결은 유지

## 추론과 추천

- 추론: 채널 설명이 사진 자료에 들어 있으므로(F5) 새 서버에도 남을 가능성 높은 편. G1 전까지 미확인
- 추론: 역할과 채널별 권한을 따로 넣지 않은 템플릿이 가장 단순. 사용자 혼자 쓰는 서버에서는 봇이 모든 채널을 보게 됨. G3에서 확인
- 추천: 이름 대신 채널 설명의 꼬리표로 찾기. 이유는 [설계](../plans/discord-server-template-design.md#채널-찾기)
- 추천: 원본 서버를 유지관리자의 평소 서버와 분리. 이유는 F6. 2026-12-26 결정: 개인 계정의 새 빈 서버
