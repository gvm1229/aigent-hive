# 사용자 폴더 세션 전용 작업 폴더

> Plan version: 미정(0.17.0 추가 또는 0.17.1, 유지관리자 선택 대기)
> Scope: product
> State: 계획 작성 완료, 구현 시작 전. 버전 확정 때 해당 버전 번호로 항목 번호 재부여

진입: 유지관리자 요청(2026-11-29). 프로젝트에 묶이지 않은 간단한 작업을 사용자 폴더(Windows `C:\Users\<name>`, macOS `/Users/<name>`)에서 실행하면 작업마다 파일·폴더가 사용자 폴더 바로 아래에 생겨 쌓임. Windows와 macOS 모두 같은 문제

## 현재 상태 (2026-11-29, 이 PC 확인)

- 사용자 폴더 바로 아래 항목 140개. 대부분은 도구 설정 폴더(`.claude`, `.cargo` 등)와 운영체제 기본 폴더
- 작업 결과로 보이는 항목 예: `SCHEDULE_HANDOFF_CC.md`, `Unity-install-diagnosis-plan.md`, `Downloads-organization-proposal-2026-08-31.md`, `Downloads-organization-20260831/`, `codex-bank-reset-check.{ps1,sh,log}`, `install-pyenv-win.ps1`, `yamato_weapon_movesets_rough.xlsx`, `des-temp/`, `des-temp-previous-20261017/`, `des-temp-tools/`, `taobao-refund-3317126520022026090/`, Hive 개발 시험 흔적 `hive-012-screen/`, `hive-017-screen/`, `hive-160-hook/`, `hive-a4-empty/`, `hive-a4-t3/`, `hive-setup-empty/`, `hive-setup-empty-codex/`
- 위 목록은 이름과 날짜로 추정한 것이며 만든 주체는 미확인. 어떤 항목도 아직 이동·삭제 없음

## 결정

- 적용 조건: 세션 시작 폴더가 사용자 폴더 **그 자체**일 때만. `Documents`·프로젝트 폴더 등 하위 폴더와 다른 모든 폴더의 세션은 영향 없음
- 작업 폴더: 기본 `~/hive-workspace/`. 작업마다 `~/hive-workspace/<YYYY-MM-DD>-<짧은-이름>/` 하위 폴더 사용. 위치는 전역 설정에서 변경 가능
- 사용자 폴더 판별: 경로를 실제 경로로 정규화한 뒤 비교. Windows는 `USERPROFILE` 기준, 대소문자 무시. macOS·Linux는 `HOME` 기준, 심볼릭 링크 해석
- 막는 범위: 사용자 폴더 바로 아래에 **새** 파일·새 폴더를 만드는 것만. 이미 있는 파일 수정, 점으로 시작하는 도구 설정 경로(`~/.gitconfig`, `~/.claude/` 등), `~/hive-backups/`, 작업 폴더 안은 허용
- 강제는 세 겹
  1. 지침: Hive 사용자 지침 표시 블록(Claude·Codex·Antigravity)에 "세션 시작 폴더가 사용자 폴더이면 새 파일은 모두 `~/hive-workspace/<날짜>-<이름>/` 안에 만들기" 문장 렌더
  2. 쓰기 차단(Claude): Hive 플러그인 훅이 `Write`·`NotebookEdit`·새 파일을 만드는 `Edit` 호출 직전에 위 조건을 검사하고, 사용자 폴더 바로 아래의 새 경로면 거부하며 작업 폴더 경로를 안내
  3. 사후 점검(Claude): 세션 시작 때 사용자 폴더 바로 아래 목록을 기록하고, 세션 끝에 새로 생긴 항목을 비교해 알림. 셸 명령으로 만든 파일처럼 2번이 못 막는 경우를 잡기 위함. 자동 이동 없이 옮길지 묻기만
- Codex·Antigravity: 훅 지원 미검증이라 지침 겹만 적용하고 그 한계 표시. Codex 사용은 유지관리자 지시 전까지 보류 상태
- 기존 항목 정리: Hades가 사용자 폴더 바로 아래 후보를 미리 보여 주고, 사용자가 고른 항목만 `~/hive-workspace/_archive-<날짜>/`로 이동. 운영체제·앱 항목(`AppData`, `OneDrive`, `NTUSER.DAT*`, `Library` 등)과 점으로 시작하는 항목은 후보에서 제외. 자동 선택 없음

## 항목

- [ ] [HOME-001] 사용자 폴더 판별과 작업 폴더 경로 계산
  - state: agent-owned; 장소: cloud
  - 변경: Rust 공통 함수 `is_user_home_session(cwd)`와 `home_workspace_dir(date, slug)`. 설정 키 `home_workspace.enabled`(기본 true), `home_workspace.path`(기본 `~/hive-workspace`)
  - 확인: Windows 대소문자·`~` 표기·심볼릭 링크 고정물, macOS `/Users/<name>`와 `/private` 경로 고정물, 하위 폴더는 false인 부정 사례

- [ ] [HOME-002] 지침 겹
  - state: agent-owned; depends: HOME-001; 장소: cloud
  - 변경: 사용자 지침 렌더러가 세 호스트 표시 블록에 작업 폴더 규칙 한 줄 추가. 설정이 꺼져 있으면 렌더 생략
  - 확인: 렌더 결과 스냅숏, 외부 지침 바이트 보존 시험

- [ ] [HOME-003] Claude 쓰기 차단 훅
  - state: agent-owned; depends: HOME-001; 장소: cloud
  - 변경: Hive 플러그인 훅에 `PreToolUse`(대상 `Write|Edit|NotebookEdit`) 처리 추가. 세션 시작 폴더가 사용자 폴더이고 대상이 사용자 폴더 바로 아래의 새 경로면 거부 응답과 안내 문구 반환. 그 밖에는 통과
  - 확인: 사용자 폴더 세션의 새 파일 거부, 기존 파일 수정 허용, 점 경로 허용, 작업 폴더 허용, 프로젝트 폴더 세션은 전부 통과(부정 사례)

- [ ] [HOME-004] 세션 끝 새 항목 알림
  - state: agent-owned; depends: HOME-001; 장소: cloud
  - 변경: 세션 시작 훅이 사용자 폴더 바로 아래 이름 목록을 `~/.hive` 아래 세션별 파일에 기록, 끝 훅이 비교해 새 항목을 알리고 옮길지 질문. 기록 파일은 세션 끝에 삭제
  - 확인: 셸로 만든 새 파일 감지 시험, 프로젝트 폴더 세션에서는 기록 자체를 생략

- [ ] [HOME-005] 기존 항목 정리 미리 보기
  - state: agent-owned; depends: HOME-001; 장소: cloud
  - 변경: Hades의 `hive storage` 아래 사용자 폴더 정리 미리 보기와 선택 이동. 제외 목록은 위 결정 기준. 이동만 하고 삭제 없음
  - 확인: 제외 항목이 후보에 나오지 않는 시험, 선택 항목만 이동되는 시험

- [ ] [HOME-006] 이 PC와 macOS 실제 확인
  - state: agent-owned; depends: HOME-002, HOME-003, HOME-004, HOME-005; 장소: local
  - 변경 없음. 이 PC(Windows)의 사용자 폴더에서 Claude 세션을 열어 새 파일이 작업 폴더로 가는지 확인. macOS 실제 확인은 macOS 기기 접근 가능 시점에 진행, 그 전까지 미검증으로 표시
