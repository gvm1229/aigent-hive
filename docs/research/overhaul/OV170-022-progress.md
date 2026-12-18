# OV170-022 진행 기록 — 브라우저 선택과 세션 탭 다시 쓰기

- 기준일: 2026-11-28, 실행 장소: cloud 세션. 항목은 아직 미완료

## 완료

- 전역 설정 `tools` 절의 `user-browser`: `default-browser`(기본)·`in-app`. 사용자 설정 `browser.target`, `browser.reuse_active_tab`(기본 `true`), `browser.detected_default`
- 판별: 설정 Skill이 운영체제 기본 브라우저를 읽기 전용 질의로 한 번 읽어 기록(Windows `UserChoice` ProgId, macOS LaunchServices `https` 처리기, Linux `xdg-settings`). `crates/hive-cli/src/browser.rs`가 Chromium 계열(Chrome·Chromium·Edge·Brave·Whale·Vivaldi·Opera·Arc)과 대조, 아니거나 실패면 Chrome. Hive 자체 프로세스 실행 없음
- 지침 겹: 전역 Hive 블록에 미리 보기 브라우저, 탭 규칙(2026-12-18부터 세션이 이미 연 탭 다시 쓰기, 아래 결정), Whale의 Claude in Chrome 지원 미검증 안내
- 시험: 세 OS 고정물(Chromium·비 Chromium·판별 실패), 지침 문구(기본·Whale·앱 내장·탭 재사용 끔), 빈 설정 기본값, 설정 화면 스냅샷

## 남은 범위

- 강제 겹(Claude): 2026-11-28 local 구현 완료(아래). 이 PC의 실제 `~/.claude/settings.json` 적용은 사용자 승인 대기
- 강제 겹(Codex): MCP 도구별 끄기 지원 조사 미완료. 확인 전에는 지침 겹만
- 실제 확인(local): Whale 기본 설정으로 Claude·Codex 동작([local 인계](OV170-local-handoff.md))
- 실행 파일 위치 기록: 판별 값만 기록, 실행 파일 경로 미기록

## local 조사(2026-11-28, 이 Windows 11 Pro PC)

- 기본 브라우저: `UserChoice` `ProgId` 값 `WhaleHTM`(읽기 전용 조회). `browser::recognize`의 `whale` 표지와 맞아 Whale로 판별
- Claude in Chrome 연결: 연결 확인. `list_connected_browsers` 결과 Windows 로컬 브라우저 1개 연결·사용 중, 실행 중인 브라우저는 `whale` 프로세스뿐(`chrome` 없음), Claude 확장(`fcoeoabgfenejglbffodgkkbkcdhcgfn`)은 Whale `Profile 1`에만 설치. 탭 조작은 미실행: 이 세션의 탭 묶음이 없어 확인하려면 새 탭을 만들어야 하므로 보류
- 빈틈: 지침에 Whale이 나오려면 `browser.detected_default`가 기록돼야 함. 이 값은 `user-setup` Skill이 OS 조회 결과를 답변 파일에 넣을 때만 기록. 사람이 터미널에서 `hive setup --scope user --section tools`를 직접 실행하면 기록되지 않아 지침이 Chrome으로 나옴. Hive 안에서 직접 읽으려면 작업 공간 규칙(`unsafe_code = "forbid"`) 때문에 레지스트리 읽기용 새 의존성(예: `winreg`) 필요. 결정 대기
- Codex 강제 겹 조사: 설치된 `codex-cli 0.171.0` 실행 파일의 설정 구조(`RawMcpServerConfig`)에 MCP 서버별 `enabled_tools`·`disabled_tools` 키 있음. `codex features list`에 `browser_use`·`browser_use_external`·`browser_use_full_cdp_access`(모두 stable·활성) 있음. Codex의 브라우저 조작은 개별 MCP 도구가 아니라 `node_repl`·`cua_repl` 서버와 기능 스위치로 제공
  - 지원되는 방식: 앱 내장 브라우저 끄기 `features.browser_use=false`, 외부 Chrome 조작 끄기 `features.browser_use_external=false`, MCP 서버 단위 `disabled_tools`
  - 지원되지 않는 방식: 새 탭 열기만 따로 막기. 탭 도구가 별도 MCP 도구 이름으로 노출되지 않아 지침 겹만 적용
  - 미검증: 두 기능 스위치가 실제로 어느 브라우저를 끄는지의 실행 확인. 문자열과 기능 목록만 확인

## Claude 강제 겹(2026-11-28 local)

- 명령: `hive setup --scope user --section tools --claude-browser-deny preview`, `... apply --confirm <digest>`, `... revert`(미리 보기)와 `... revert --confirm <digest>`
- 추가 항목: `default-browser`는 `mcp__Claude_Browser__*`, `in-app`은 `mcp__claude-in-chrome__*`. 탭 재사용이 켜져 있으면 반대쪽 새 탭 도구 하나 추가
- 적용 순서: 미리 보기 지문 일치 확인, `<user-root>/hive-backups/`에 검증된 백업, 되돌리기 기록 `.hive/state/claude-browser-deny.json`, `permissions.deny`만 고치고 다른 바이트 보존
- 되돌리기: 적용 직후 그대로면 원래 바이트 복원, 바뀌었으면 Hive가 넣은 항목만 제거. 브라우저 선택이 바뀐 뒤에는 먼저 되돌리기 요구
- 시험: `cargo test -p hive-cli --bin hive claude_browser_deny` 7개 통과(Windows 11, 이 PC, 임시 폴더만 사용)
- 지침 문구에는 명령 줄 미추가. 설정 `tools` 절 결과에 선택 제안으로 표시

## 시험판 설치 뒤 확인(2026-11-28, `0.17.0-test.2`)

- 갱신 뒤 세 호스트 전역 지침의 미리 보기 줄: "항상 Chrome에서 열기". 갱신은 기본 브라우저 판별 값을 기록하지 않으므로 Whale 대신 Chrome으로 표시. 위 빈틈이 실제 설치에서도 재현
- 판별 값 기록 시도: `user-setup` Skill과 같은 답변 묶음(`browser.detected_default: WhaleHTM`)의 미리 보기는 통과. 적용은 2026-11-20에 미리 보기 단계에서 멈춘 사용자 설정(사용량 감시 켜기 단계) 때문에 충돌로 거부. 이 PC의 설정 변경 0건
- 제품 빈틈: 오래 멈춘 설정은 `--resume` 말고 버리는 방법 부재. 관계없는 설정 절 변경까지 계속 차단

## Whale 기록(2026-11-29, `0.17.0-test.3`)

- 멈춘 초안 정리 뒤 `browser.detected_default: WhaleHTM` 적용 성공. Claude·Codex·Antigravity 전역 지침 모두 "항상 Whale에서 열기", Whale의 Claude in Chrome 안내 한 줄 포함
- 남은 범위: 사람이 터미널에서 설정할 때의 기본 브라우저 판별(`winreg` 결정 대기), 새 세션에서 실제 미리 보기 요청 확인

## 터미널 설정·갱신의 기본 브라우저 판별(2026-12-07, local)

- 결정(구현 세션, 남은 결정 대기 항목 처리): 레지스트리 라이브러리(`winreg`) 같은 새 의존성 없이, 설정에 판별 값이 없으면 지침을 쓸 때 운영체제의 읽기 전용 명령을 실행해 같은 값 조회. Windows `reg query HKCU\...\UrlAssociations\https\UserChoice /v ProgId`, macOS `defaults read com.apple.LaunchServices/com.apple.launchservices.secure LSHandlers`의 `https` 처리기, Linux `xdg-settings get default-web-browser`. 바꾸는 것 없음, 실패하면 지금처럼 Chrome
- 적용 범위: `user-setup` Skill이 기록한 `browser.detected_default`가 있으면 그 값이 우선. 없을 때(터미널 설정, `hive update`, 설치)만 운영체제 조회
- 시험: `reg query`·`defaults read` 출력 해석 단위 시험(시험 중 실제 기계 조회 없음), 기존 지침 문구 시험 그대로 통과
- 실측(Windows 11 이 PC, 2026-12-07): 실제 `reg query` 출력이 `ProgId    REG_SZ    WhaleHTM`으로 해석 형식과 일치. 판별 값을 지운 설정으로 임시 사용자 루트에 설치하니 Claude 전역 지침이 "항상 Whale에서 열기"와 Whale 안내 한 줄을 씀(이전에는 Chrome)
- 미확인: macOS·Linux 실제 기계 조회(해석 시험만), 새 세션에서 실제 미리 보기 요청을 Whale로 여는지는 최종 시험판 뒤 이 PC 확인 묶음에서
- 검토 194 반영: 해석 함수는 해당 운영체제와 시험 빌드에서만 컴파일(다른 운영체제의 안 쓰는 함수 오류 해결). 조회 명령은 3초 시간 제한(넘으면 명령 종료, Chrome으로 대체), 한 실행에서 한 번만 조회. `HIVE_BROWSER_DETECT=off`로 조회를 끄며 CI 전체에 이 값을 설정해 실행 기계의 기본 브라우저에 시험이 기대지 않게 함
- 판별 값은 설정에 저장하지 않음(의도): 사용자가 기본 브라우저를 바꾸면 다음 갱신 때 지침 문구도 바뀜
- 나중 보강: 최신 Windows 일부 판의 `UserChoiceLatest` 키(이 PC는 `UserChoice`로 `WhaleHTM` 확인)

## 남은 Agent 몫 마무리(2026-12-17, local)

- 실행 파일 위치: 기본 브라우저 판별 값으로 프로그램 위치를 읽기 전용으로 조회. Windows `reg query HKCR\<ProgId>\shell\open\command /ve`(값 이름이 `(Default)`·`(기본값)`처럼 언어마다 달라 첫 문자열 값 사용), macOS `mdfind`로 번들 ID 검색, Linux 데스크톱 파일의 `Exec=` 줄. 판별 값이 영문·숫자·`.`·`-`·`_`만일 때만 조회, 3초 제한과 `HIVE_BROWSER_DETECT=off`는 기존 조회와 동일
- 기록 위치: `hive setup --scope user --section tools` 결과의 `browser` 항목(`preview_browser`, `detected_default`, `detected_from`(`setup`·`os`·`none`), `executable`, `reuse_active_tab`). 개인 경로라 호스트 지침과 설정 파일에는 쓰지 않음(의도)
- Codex 한계 표시: 사용자 루트에 `.codex`가 있으면 같은 결과에 `codex.enforced: false`와 한계 문장(새 탭만 막는 도구별 스위치 없음, Hive의 Codex 설정 변경 없음, 지침 겹만 적용). 기능 스위치(`features.browser_use` 등)는 어느 브라우저를 끄는지 실행 확인 전이라 미사용
- 시험: 해석 단위 시험(영문·한국어 `reg` 출력, 따옴표 없는 경로, 데스크톱 파일 절 구분, 판별 값 검사)과 결과 항목 시험(설정 값·운영체제 조회·판별 실패·앱 내장, Codex 표시). 시험 중 실제 기계 조회 없음

## 사람 확인 대기(owner: 이 PC 사용자)

1. Claude 강제 겹 실제 적용(선택, 사용자 승인 필요): `~/.claude/settings.json`을 바꾸므로 먼저 사용자가 정한 백업 폴더(`<backup-dir>`, 기본 `~/hive-backups`)에 날짜 붙은 사본을 만든 뒤 진행
   - `Copy-Item "$HOME\.claude\settings.json" "<backup-dir>\claude-settings-$(Get-Date -Format yyyyMMdd-HHmmss).json"`
   - `hive setup --scope user --section tools --claude-browser-deny preview --output json`에서 추가 항목(Whale 기본이면 `mcp__Claude_Browser__*`와 `mcp__claude-in-chrome__tabs_create_mcp`)과 `digest` 확인
   - 승인하면 `hive setup --scope user --section tools --claude-browser-deny apply --confirm <digest> --output json`. 되돌리기는 `... revert` 미리 보기 뒤 `... revert --confirm <digest>`
2. 최종 시험판 설치 뒤 새 세션 확인: Claude Code와 Codex 새 세션에서 "localhost 미리 보기 열어 줘" 요청 → Whale에서 열리는지 기록. 탭 확인은 아래 "탭 규칙 변경"의 다시 확인 항목으로 대체. Codex는 지침 겹만이라 어기면 한계로 기록
3. `hive setup --scope user --section tools --output json` 결과의 `browser.executable`이 Whale 설치 위치로 나오는지 확인. 2026-12-17 이 PC의 실제 `reg query HKCR\WhaleHTM\shell\open\command /ve` 출력은 `(Default)    REG_SZ    "C:\Program Files\Naver\Naver Whale\Application\whale.exe" --single-argument %1`로 해석 시험 형식과 일치, `hive` 명령을 거친 결과는 미확인

## 탭 규칙 변경(2026-12-18, cloud)

- 근거: 이슈 #373의 Windows 확인(`0.17.0-test.23`, Claude 데스크톱 앱 Code 탭). Claude in Chrome의 `tabs_context_mcp`가 "This session has no tab group of its own"을 돌려주고 사용자의 현재 탭은 안 보임. `navigate`가 빈 세션에서 새 창·새 탭 묶음을 만들어 그 탭에서 열림. 호스트 브라우저 도구는 세션이 연 탭만 다루므로 "사용자가 지금 보고 있는 탭에서 작업" 규칙은 도구 수준에서 지키기 불가
- 결정(유지관리자): 에이전트는 자기 세션이 이미 연 탭을 다시 쓰고, 세션이 연 탭이 없을 때만 새 탭을 엶. 사용자가 따로 말하면 그 말이 우선
- 바꾼 곳: Claude·Codex·Antigravity 전역 지침 블록의 탭 줄(`user_install.rs` `browser_rules`), 설정 질문 `user-browser` 도움말(`harness/setup/questions.yml`), 이 기록·계획·출시 문서. 설정 키 `browser.reuse_active_tab`은 이름 유지(기존 설정 호환), 뜻만 "세션 탭 다시 쓰기"로 바뀜. 질문 `revision`은 그대로(답의 뜻이 같아 재질문 불필요)
- 그대로 둔 곳: `tests/fixtures/managed-blocks/0.17.0-test.14-*.md`는 출시된 바이트 고정물이라 옛 문구 유지. 갱신하면 새 블록으로 바뀌는지 기존 시험이 확인. 위 2026-11-30 기록(OV170-022.md)도 당시 관찰이라 유지
- Claude 강제 겹 결정: `mcp__claude-in-chrome__tabs_create_mcp`(앱 내장 선택이면 `mcp__Claude_Browser__tabs_create`) 차단 유지. 새 규칙은 이미 연 탭이 있으면 새 탭을 막는 것이라 이 차단과 일치. 첫 탭은 위 확인처럼 `navigate`가 세션에 탭이 없을 때 스스로 만들어 차단 상태에서도 얻기 가능. 차단 항목이 그대로라 이미 적용된 기록(이 PC의 test.23 적용 포함)은 `current`로 남고 `revert`도 그대로 동작
- 위험: 첫 탭을 `navigate`의 자동 생성에 기댐. 확장이 이 동작을 바꾸면 차단 상태의 세션이 탭을 못 얻을 위험. 그때는 `... --claude-browser-deny revert` 뒤 다시 결정
- 다시 확인(local, 출시 뒤 PC 작업): 차단이 적용된 Whale PC의 새 Claude 세션에서 ① 첫 `navigate`가 새 탭 하나를 열고 ② 두 번째 미리 보기 요청이 같은 탭을 다시 쓰며 새 탭을 만들지 않는지, 새 전역 지침에 "이 세션이 이미 연 탭" 줄이 있고 "보고 있는 탭" 문구가 없는지 기록. Codex 새 세션은 지침 겹만이라 어기면 한계로 기록
