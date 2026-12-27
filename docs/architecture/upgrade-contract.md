# 업그레이드 계약(U1–U9)

- 목적: 얼마나 오래된 Hive에서 어떤 새 버전으로 올라가도 `hive update` 한 번으로 끝나게 하는 코드 구조 규칙. Codex CLI·Claude Code CLI처럼 몇 달·수백 버전 차이도 갱신 한 번이 목표
- 핵심 생각: 갱신이 실패하는 곳은 언제나 "옛 프로그램이 지금 상태를 이해해야 하는 곳"과 "새 프로그램이 옛 상태를 너무 엄격하게 거절하는 곳". 그래서 옛 프로그램은 새 프로그램을 받아 넘기기만 하고, 기록 변환과 구조 변경은 전부 새 프로그램이 같은 `hive update` 실행 안에서 끝내며, 다시 만들 수 있는 상태는 맞지 않으면 버림
- 우선순위(사용자 결정, 2026-12-08): 새 기능과 구조 변경이 실제로 적용되는 것이 최우선. 갱신 뒤 옛 구조가 남으면 실패. 0.17.0은 필요하면 깨지는 변경도 허용하는 마지막 버전이고, 0.17.0 뒤에는 깨지는 변경 없이 U3 이전 사슬로만 개발
- 검증 비용: 버전 수가 아니라 스키마 수에 비례(U9). 큰 버전 행렬은 0.17.0에서 이 계약을 처음 증명할 때 한 번만 실행([OV170-089](../research/overhaul/OV170-089.md))
- 적용 범위: Hive 제품 코드 전체(갱신, 설치, 설정, 지식, 사용량 감시, 프로젝트 맞추기)
- 지킬 옛 상태(유지관리자 결정, 2026-12-17): 정식판(npm `latest`, 정식 태그)에 나온 기능·이름·키·파일 형식·동작만. 지금 만드는 버전이나 그 번호 시험판에서 처음 나온 것은 새것: 변경 자유, 옛 이름·변환 코드·별칭·읽기 경로 유지 금지. 시험판 설치는 이전 대상에서 제외. 상세: [개발 흐름](../../.agents/directives/references/development-workflow.md#backward-compatibility)
- 계약을 어기는 PR은 CI 실패가 목표. 아래 "강제" 칸의 시험·검사는 [OV170-090](../research/overhaul/OV170-090.md)의 후속 작업으로 구현

## 용어

- 사용자 자료: 지식 claim, 설정 답, 프로젝트 파일, 사용자 수정이 들어간 지침. 잃으면 되돌릴 수 없는 것
- 파생·임시 상태: 진행 기록, 거래 기록, 일지, 잠금, 색인, 캐시, 미리 보기, 실행 중 상태. Hive가 다시 만들 수 있는 것
- 넘김: 옛 프로그램이 새 프로그램을 내려받은 뒤 마무리를 맡기려고 새 프로그램을 부르는 명령과 그 결과 형식

## U1 옛 프로그램은 받아서 넘기기만

- 규칙: 지금 깔린(옛) 프로그램의 갱신 단계는 최신 프로그램을 받아 원자적으로 바꿔 끼우고 새 프로그램에 넘김까지만. 넘기기 전에는 Hive 상태(설정·진행 기록·거래 기록·잠금)의 읽기·검증·수정 금지
- 뜻 주의: "갱신이 Hive 기록을 고치지 않음"이 아님. 기록 변환과 구조 변경(예: 0.17.0의 `.hive/project.toml`·`project.lock`)은 같은 `hive update` 실행 안에서 새 프로그램이 반드시 끝냄(U2)
- 이유: 갱신 단계가 상태를 읽으면, 상태가 망가졌을 때 그 상태를 고칠 새 프로그램도 못 받는 막다른 길. 0.15.2 macOS 사용자 사례
- 허용: 사용자 루트 위치 찾기, 네트워크·설치 주인 판단, 언어 같은 표시 선택(읽기 실패 시 기본값)
- 교체는 설치마다 한 번에 하나([OV170-363](../research/overhaul/OV170-363.md)). 잠금은 사용자의 `.hive`가 아닌 설치 폴더에 있고, 잠금을 만들지 못해도 갱신은 계속. 뒤에 온 갱신은 기다린 뒤 설치된 버전을 다시 확인하고, 이미 최신이면 교체 없이 종료 0. 교체 중의 다른 명령은 재설치를 안내하지 않음(강제: Rust `update_activation::turn::tests`·`update_activation::tests::overlapping_updates_install_once_and_all_succeed`, 적합성 `OverlappingProgramUpdates`·`NpmLauncherDuringAnUpdate`)
- 설치 확인 화면도 저장 설정을 읽지 않음(OV170-103 A1). 실제 넘김에서는 설치 뒤에도 옛 프로그램이 저장 호스트 기록을 읽지 않고 새 프로그램의 `__complete-user-update`에 전부 맡김. 망가진 호스트 기록이 새 프로그램 설치를 막는 일 없음
- 강제: 정적 검사 `scripts/check-update-first.py`. 넘김 전 함수(`update_activation::run`에서 넘김까지, 그리고 `update_flow_with_projection_channel`의 `installer.install` 앞부분)가 부를 수 있는 모듈 허용 목록을 두고, `user_setup`·`progress_store`·`user_install` 상태 읽기 함수가 호출 그래프에 나오면 실패. Rust 시험 `update_activation::tests::broken_saved_state_is_left_to_the_new_program`: 망가진 저장 상태는 넘김 뒤 새 프로그램 몫. Windows Rust 시험 `update_activation::direct_replacement::tests::update_continues_with_a_pending_direct_replacement_record`: 직접 설치 교체 기록이 남아 있고 옛 실행 파일이 아직 잠겨 있어도 갱신 계속, 정리는 나중 재시도. 정적 검사는 그 두 구간에서 `update_activation.rs`와 하위 모듈의 함수로 이어지는 호출(일반·`super::`·`<하위 모듈>::`)을 끝까지 추적, 도달한 함수의 `crate::` 참조는 허용 목록(이유 포함)만 허용. 실패가 갱신을 막을 수 없는 도우미(`resume_direct_replacement`, `selected_language`) 아래는 금지 읽기만 검사. 메서드 호출과 다른 모듈 함수 안쪽은 미추적

## U2 기록 변환은 새 프로그램이 같은 실행 안에서 끝까지

- 규칙
  - 넘김을 받은 새 프로그램이 같은 `hive update` 실행 안에서 사용자 루트와 등록된 모든 프로젝트의 기록 변환·구조 변경을 끝냄. 옛 프로그램은 미래 형식을 알 필요 없음
  - 넘김 없이 올라온 경우(`npm install -g` 직접 실행, 에이전트가 다른 명령부터 부름)는 새 프로그램의 첫 실행(어떤 명령이든)에서 같은 변환
  - 이전 완료는 `~/.hive/migrations/<버전>.done`(파생 상태)로 표시. 등록 프로젝트 하나라도 변환이 남으면 완료 표시 없음: 일부만 끝난 실행은 완료 표시를 지우고 `pending` 표시에 남은 프로젝트를 기록
  - 완료 표시는 변환한 프로젝트 목록(`projects`)과 그 개수(`projects_migrated`)를 기록. 보고 줄도 변환한 프로젝트 이름을 모두 표시
  - 표시 폴더 분실에도 변환 완료: 등록 프로젝트에 남은 옛 구조만으로 다음 명령이 변환 재시작. 남은 옛 구조가 없으면 쓰기 0
  - 완료 표시가 있어도 남은 옛 구조 확인: 보통 명령은 현재 프로젝트(`--target` 또는 작업 폴더)의 `project.toml`·`project.lock`·옛 설정 파일 존재 확인(`stat`)만, `hive update`는 등록된 모든 프로젝트. 남은 옛 구조가 있으면 변환하고 완료 표시 갱신. 명령마다 전체 검사 없음
  - 변환이 계속 실패하는 프로젝트: `pending` 유지, 다른 폴더의 보통 명령은 이전 재실행 없음. 재시도는 `hive update`와 그 프로젝트 안의 명령(실패 뒤 10분 대기)에서만. 병합 대기 프로젝트만 매 명령 확인
  - 이 제품의 기준 기록에 `package_version`이 없으면 정식 출시 전 개발 빌드가 쓴 기록: 가장 이른 꾸러미로 보고 앞으로 옮김. 정식판과 시험판은 언제나 `package_version` 기록
  - 개발 빌드 기록은 인증된 병합 기준이 아님. 목록이 이 프로그램과 달라도 기준 기록이 없는 프로젝트와 같은 규칙: 그 기록과 바이트가 같은 파일만 새 바이트로 바꾸고, 나머지 파일은 사용자 수정으로 보고 바이트 유지. 목록 차이만으로 실패 금지
  - 다시 만들기(`rebuild`)가 임시 폴더에 새로 그린 기준 기록은 이 프로젝트의 인증 기준이 아님(설정·Skill 제공 기록 차이): 꾸러미 없이 기록해 뒤의 동기화가 같은 규칙으로 처리. 두 Skill 목록이 맞을 필요 없음, 플러그인 Skill은 불일치가 아님. 개발 빌드가 쓴 Skill 제공 기록(`skill-providers.json`, 꾸러미 없음)도 증명에서 제외
  - 다른 프로젝트를 다룬 실행이 남긴, 아직 시도하지 않은 프로젝트(`untried`)는 재시도 대기 없이 그 프로젝트의 첫 명령에서 변환. 완료 표시의 `projects`는 현재 구조인 등록 프로젝트 전체
  - 전부 아니면 전무: 변환이 건드릴 수 있는 파일을 백업 뒤 먼저 읽어 두고, 변환이 실패하면 프로젝트를 변환 전 바이트 그대로 되돌림. 기준 기록·`project.toml`·`project.lock`의 일부만 남는 일 없음
  - 보기만 하는 명령은 변환 없음: `hive update --check`(위치 무관), `--help`·`--version`, `hive doctor`·`check-target`, 요청마다 도는 훅 `hive knowledge prompt-context`. 이전 표시·프로젝트·백업 폴더 쓰기 0
  - 저장된 사용자 답은 변환 뒤에도 그대로: `project_kind`는 저장값 유지, 감지 결과는 제안(`project_kind_suggestion:`)과 덧붙는 `project_profile`만. 옛 형식의 `origin: default` 기록도 덮어쓰기 근거 아님
  - 직접 고른 Skill 목록(`skills.mode: individual`): 추천 묶음 전환 금지. 이름 변경표(`harness/skills/retired-names.yml`)로만 옮김(예: `run`·`run-checkpoint`·`run-handoff`·`run-resume` → `athena` 하나, `team-execution`·`multi-goal` → `orchestrator`, `judge`·`judge-evidence` → `advisor`(PR #262), `verified-workflow` → `autonomous-workflow`), 표에 없는 제거 Skill은 이유와 함께 제외. `harness.toml`의 `selected_project_skills`도 같은 목록. 첫 실행 보고 줄과 완료·대기 표시의 `skill_changes`에 옛 이름 → 새 이름과 제외 이유 기록
  - 옛 설정 파일 7개(`role-seeds.yml`·`knowledge-scope.yml`·`approved-skills.yml`, `project-base.json`·`project-overrides.json`·`active-skills.yml`·`skill-providers.json`)는 `project.toml`·`project.lock` 구역으로 바이트 그대로 이동. 답·승인 구역은 사용자 수정 포함 바이트 일치. Hive 자체 기록(기준·덮어쓰기 기록, Skill 목록·제공 기록)만 이 버전의 파일 기준으로 다시 기록하고 Skill 이름 차이는 이름 변경표 범위
  - `npm install -g` 뒤 첫 명령이 설정 보기(`setup --show`)여도 첫 실행 변환 실행. 적용하는 `setup`·`install`과 훅만 다음 명령으로 미룸
  - 같은 제품 버전의 시험판 사이도 같은 규칙([OV170-299](../research/overhaul/OV170-299.md)): 완료 표시가 있어도 호스트의 Hive 파일이 이 꾸러미 판(시험판 번호 포함)보다 오래됐으면 첫 보통 명령이 질문 없이 갱신. 실패하면 남은 호스트와 다음 명령을 표시하고 10분 뒤 재시도. 같은 판으로 끝난 실행이 옮기지 못한 사본(완료 표시의 `hosts_left`)은 반복 시도 없음(강제: `test_update_interaction.py::test_the_first_command_refreshes_the_copies_of_an_earlier_test_of_this_version`, Rust `upgrade::first_run::tests::an_earlier_test_copy_starts_the_update_although_the_product_is_done`)
  - 선택한 호스트의 실행 파일이 없거나(호스트 앱 삭제) 호스트 앱이 자기 파일을 잡고 있으면(`reason=host-folder-locked`, Windows os error 32·33, Unix os error 16. Windows os error 5는 Hive 플러그인 파일이 실제로 열려 있을 때만) 그 호스트만 확인 안 됨으로 보고하고 사용자 갱신·프로젝트 변환·완료 표시는 끝까지 진행(종료 0). Antigravity만 고른 사용자의 잠금도 갱신 전체 실패가 아님(#246 계약 변경, #253)
  - 잠긴 호스트는 설치 전 단계(사용자 수정 보존, 끊긴 설치 정리)에서도 그 호스트만 건너뜀. 직접 실행한 `hive install`·`--recover`와 첫 실행 자동 갱신도 같은 규칙. 잠긴 동안 그 호스트의 설치 시도 없음. 앱을 닫은 뒤의 갱신이 사용자 수정 보존과 끊긴 설치 정리를 먼저 실행([OV170-340](../research/overhaul/OV170-340.md), 강제: `SkippedHostRefreshConformance`)
  - 건너뛴 호스트는 출력과 JSON(`unverified_reasons`·`pending_host_refresh`)에 호스트·이유·다음 단계(잠금은 앱을 닫고 `hive update` 재실행, 삭제는 다시 설치)를 적고, `~/.hive/install/pending-host-refresh.json` 대기 표시에 같은 내용 기록. 응답 없는 호스트도 대상. 남은 사본의 정확한 판(`0.17.0-test.N`)은 `~/.hive/install/host-packages.json`(파생 상태)에서 읽어 갱신 결과·`hive doctor`·세션 시작 안내에 표시
  - Hive의 호스트 플러그인 사본(`.hive/marketplaces/<host>/plugins/aigent-hive`)은 소유 기록이 호스트 stage(호스트 CLI만 씀)와 묶여 있어 호스트 없이 새로 쓰기 불가. 그래서 Antigravity(앱이 자기 stage 사본만 읽음)의 옛 사본은 `.hive/install/pending-host-refresh/`로 이동. 설치 위치에 옛 안내가 조용히 남는 일 없음
  - 옛 버전이 호스트에 등록한 플러그인 모양은 Hive 소유 이전 상태로 받아들이고, 갱신이 백업 뒤 지금 모양으로 다시 등록. 받아들이는 옛 모양은 `harness/setup/legacy-antigravity-plugin-shapes.json` 목록만(0.9.0–0.17.0-test.18의 Antigravity `["skills"]`). 모양은 구성 요소의 집합으로 비교(순서 무관). 사용자가 꺼 둔 플러그인도 모양이 맞으면 Hive 소유로 보고 갱신하되 꺼 둔 상태 유지, 다시 켜기 금지. 목록에 없는 모양은 바꾸지 않고 충돌(`hive.user-install-conflict`)로 보고. test.19에서 기대 모양이 `["skills","hooks"]`로 바뀌며 옛 모양을 모두 거부한 결함(0.11.0 사용자 갱신 실패 보고의 원인)의 수정
  - 다음 `hive update`나, 호스트를 다시 쓸 수 있게 된 뒤의 다음 보통 명령이 옮긴 사본을 되돌리고 호스트를 새로 맞춘 뒤 대기 표시를 지우고 "<host> refreshed" 출력. 아직 잠겨 있거나 없으면 대기 유지. 응답 없는 호스트의 보통 명령 재시도는 하루 한 번(강제: `CodexPluginListingConformance`)
  - 대기 중인 호스트는 `hive setup --validate`와 옛 갱신 프로그램이 부르는 `hive update --scope user --validate` 모두 확인하지 않은 호스트(`unverified_hosts`)로 보고하고 나머지 호스트만 확인. 옮긴 사본을 없어진 관리 파일로 보지 않음(OV170-117)
  - 직접 실행한 확인은 성공으로 끝나지 않음([OV170-330](../research/overhaul/OV170-330.md)). 선택한 호스트 하나라도 확인하지 못하면 종료 5와 `…-unverified` code, 호스트별 판정(`host_states`)·이유(`unverified_causes`)·다음 행동 하나. `hive update` 프로세스가 부른 `install`/`update --scope user --validate`만 위 항목의 성공 결과 유지(강제: Rust `user_install::verdict::tests`, 적합성 `UncheckedHostIsNoSuccess`)
  - 갱신이 활성화 뒤 실패해 되돌리면 Antigravity 플러그인 원본 폴더를 백업에서 먼저 되살린 뒤 다시 등록. 옛 등록 모양(hooks 없던 판의 `["skills"]`)을 그대로 되살림(OV170-115)
  - 사용자가 고친 Hive 설치 파일은 갱신을 멈추지 않음(OV170-309). 새 프로그램이 설정·호스트를 바꾸기 전에 모든 호스트를 검사해 고친 파일을 `.hive/backups/user-edits/`에 복사·기록하고, 사용자의 바이트를 제자리에 둔 채 나머지를 모두 갱신. 새 Hive 내용이 다르면 합칠 때까지 파일 이름과 `#conflict` 링크 표시. 버전을 담은 플러그인 정보 파일처럼 호스트가 검사하는 파일만 Hive 파일로 바꾸고 사용자 내용은 보관. 합치기는 발견한 AI 에이전트가 `hive update repair`로 수행(강제: Rust `user_install::tests::an_update_keeps_user_edits_in_place_and_finishes_every_host`·`an_agent_merges_new_hive_content_into_changed_files`)
  - 호스트가 따로 복사해 읽는 플러그인 사본(Claude Code·Codex의 plugin cache, Antigravity의 `~/.gemini/config/plugins/aigent-hive`)의 수정도 같은 규칙(OV170-315). 호스트가 사본을 다시 만들기 전(갱신, 설치, 설정 적용, 합치기)과 세션 시작 때 고친 내용을 원본 폴더로 이동. Hive의 cache 쓰기 금지. 설치된 판과 같은 판의 사본만 비교하고, Hive가 배포했거나 이미 기록한 옛 내용은 수정에서 제외(강제: `an_update_keeps_a_change_made_in_the_copy_a_host_loads`·`an_old_host_copy_is_not_a_change`·`two_different_changes_of_one_file_both_wait`)
  - 새 Hive 파일이 들어갈 자리에 사용자가 만든 파일도 갱신을 멈추지 않음([OV170-357](../research/overhaul/OV170-357.md)). 파일을 `.hive/backups/user-edits/`에 보관하고 합치기 목록에 기록한 뒤 Hive 파일 설치. 갱신 결과의 글과 JSON은 같은 파일 이름과 `#conflict` 링크 표시(강제: Rust `user_install::tests::own_files`·`a_complete_update_shows_the_names_and_the_link_of_its_json`, 적합성 `UserFileWhereANewHiveFileBelongs`)
  - 망가지거나 사라진 호스트 설치 기록(`.hive/install/<호스트>.json`)은 설치와 갱신을 멈추지 않음([OV170-314](../research/overhaul/OV170-314.md)). 옛 기록을 `.hive/backups/install-records/`로 옮기고, Hive가 배포한 바이트와 같은 파일만 다시 기록하며, 다른 파일은 내용 보존. 더 새로운 Hive의 기록은 예외로 거부(강제: Rust `user_install::tests::install_rebuilds_every_damaged_record_at_once`·`an_update_rebuilds_damaged_records_of_an_older_release`, 적합성 `DamagedDerivedStateNeverStopsTheUpdate`)
  - 망가지거나 사라진 `.hive/install/user-projection.json`도 설치와 갱신을 멈추지 않음([OV170-325](../research/overhaul/OV170-325.md)). 사본을 보관하고 파일과 백업에서 원본 기록을 다시 만들며, 사용자가 고친 내용은 유지. 전역 지침 파일의 깨진 표시 마커는 구역 하나로 복구하고 Hive가 쓰는 줄과 다른 줄은 모두 유지(강제: Rust `user_setup::projection_recovery::tests::every_damage_is_rebuilt_and_user_changes_stay`·`user_install::tests::broken_user_markers_end_as_one_block_and_keep_every_user_line`, 적합성 `DamagedUserProjectionRecordHeals`)
  - `.hive/marketplaces/`에서 Hive 파일의 자리를 막은 폴더·링크·파일, UTF-8이 아닌 `00-hive-user.md`, 저장된 설정과 맞지 않는 0.7.0·0.9.0의 옛 기록도 멈추지 않음([OV170-344](../research/overhaul/OV170-344.md)). 막은 항목은 읽지 않고 `.hive/quarantine/`으로 옮기고, 지침은 사용자 줄을 유지한 채 합치며, 바이트를 바꾸기 전에 사본 보관(강제: Rust `user_install::tests::plugin_damage` 묶음·`user_setup::directive_text::tests`, 적합성 `DamagedPluginFolderHeals`·`UnusualUserDirectiveNeverStopsTheUpdate`)
  - 사용자가 Hive 플러그인 폴더에 넣은 파일도 설치·갱신을 멈추지 않고, 제거와 전체 다시 설치에서 삭제되지 않음([OV170-392](../research/overhaul/OV170-392.md)). Antigravity의 두 폴더와 삭제할 폴더의 항목은 읽지 않고 `.hive/quarantine/`으로 옮겨 이름과 위치 표시(자동 삭제 없음). Codex와 Claude Code의 갱신은 Hive 폴더의 파일을 제자리 유지(강제: Rust `user_install::tests::user_files` 묶음·`a_quarantine_day_with_files_of_the_user_is_never_deleted`)
  - Codex와 Claude Code가 따로 만든 사본에 넣은 파일도 삭제되지 않음([OV170-420](../research/overhaul/OV170-420.md)). 앱에 등록이나 해제를 요청하기 전에 모든 버전 폴더에서 찾아 `.hive/backups/user-edits/`에 복사. 저장한 파일은 저장한 명령의 결과가 한 번, 제거가 다시 이름과 위치 표시([OV170-422](../research/overhaul/OV170-422.md), 강제: Rust `user_install::tests::app_copies` 묶음)
  - 지식 폴더에 있는 사용자의 어떤 파일도 설치·갱신·설정을 멈추지 않음([OV170-361](../research/overhaul/OV170-361.md)). Hive 지식이 아닌 파일은 바이트와 자리를 그대로 두고 색인에서만 제외하며, 결과의 `data.left_out_notes`·`hive doctor`·지식 검사가 파일 이름과 이유 표시. Hive 파일의 자리를 막은 항목만 읽지 않고 `.hive/backups/knowledge-notes/`로 이동(자동 삭제 없음). 색인 만들기의 실패도 끝난 설치를 되돌리지 않음(강제: Rust `hive_wiki::left_out::tests`·`user_install::tests::knowledge_notes`, 적합성 `UserNotesNeverStopHive`)
  - 도중에 끊긴 설치·갱신은 다음 적용이 스스로 완료([OV170-328](../research/overhaul/OV170-328.md)). 거래 기록이 있으면 백업으로 되돌린 뒤 진행. 거래 기록이 없으면 남은 `.hive-user-claim-*` 폴더에서 빠진 파일을 되살리고, Hive가 배포한 바이트만 삭제, 모르는 바이트는 `.hive/quarantine/`에 보관. 제자리에 있는 파일은 덮어쓰기 금지. 설치·복구·자동 재시도는 설정 잠금을 잡은 하나만 실행하고, 잠금을 이미 가진 옛 부모 갱신의 자식은 예외(강제: Rust `user_install::tests::an_update_killed_while_replacing_a_file_finishes_next_time` 묶음, `a_missing_file_without_journal_or_backup_comes_back_from_its_claim`, `a_second_command_never_writes_while_another_one_installs`)
  - 두 상태는 제거도 멈추지 않음([OV170-324](../research/overhaul/OV170-324.md)). `hive uninstall`은 승인 뒤 같은 복구를 먼저 실행하고, 고친 파일의 사본은 `.hive/backups/user-edits/`, 모르는 파일은 `.hive/quarantine/`에 보관. 미리 보기는 변경 금지(강제: Rust `user_install::tests::uninstall_repair` 묶음, 적합성 `UninstallFinishesOverDamagedRecords`)
  - 설치·복구·갱신 마무리·보관 폴더 정리는 설정 잠금(`.hive/config/setup-apply.lock`)을 쥔 명령만 실행([OV170-336](../research/overhaul/OV170-336.md)). 부모 프로세스 확인 결과와 무관하게 예외 없음. 잠금 없는 `--validate`·`--dry-run`은 읽고 보고만. 세션 시작은 잠금이 바쁘면 건너뜀. 첫 실행 갱신이 잠금을 못 얻으면 실패로 기록하지 않고 다음 명령이 이어서 진행
  - 다시 만들기의 임시 폴더는 링크를 푼 실제 경로 사용(macOS `/var` → `/private/var`). 운영체제별 임시 폴더 모양과 무관
  - Windows 직접 설치에서 옛 갱신 프로그램(0.16.1 이하)이 넘긴 갱신은 버전·설정 검증·첫 실행 변환이 모두 통과하면, 아직 실행 중인 옛 실행 파일의 정리 기록을 옆으로 옮겨 "Old program image cleanup deferred to next run" 출력 뒤 종료 0. 옛 프로그램은 이 버전의 접두 경로 정체를 못 읽어 직접 정리하면 실패. 옛 실행 파일은 실행이 끝난 뒤의 Hive 명령이 삭제하고, 기록은 파일이 사라진 뒤에만 삭제([OV170-393](../research/overhaul/OV170-393.md)). `hive update`가 지운 때에는 "Old program image cleanup finished" 보고. 그 밖의 정리 실패는 그대로 실패
  - 합격 기준: 갱신 뒤 현재 버전 구조만 존재. 옛 구조 파일 0(등록된 모든 프로젝트 포함). 옛 구조가 하나라도 남으면 실패
  - 건너뛰고 보고하기 금지. 언제나 먼저 바이트 그대로 백업, 그다음 조용히 변환
    - 커밋 안 된 Hive 수정: 작업 트리 그대로 백업 뒤 작업 트리 위에서 변환. 사용자 수정은 새 구조로 옮기고 버리는 수정 0. 옮길 자리가 없는 수정은 백업에 남기고 같은 바이트를 짝이 되는 새 파일에 기록
    - 바뀐 보호 답·승인 파일: 그 바이트 그대로 유지, 주변만 변환
    - 병합·리베이스·체리픽 진행 중: 작업 트리 쓰기 0. `pending` 표시를 남기고, 그 작업이 끝난 뒤 다음 Hive 실행에서 조용히 변환. 보고 줄은 "병합이 끝나면 자동 변환"만 말하고 사용자 행동 요구 0
- 이유: 새 기능이 실제로 적용되어야 갱신의 의미가 있음. 옛 구조를 남긴 갱신은 다음 갱신의 함정
- 강제: 적합성 시험 `test_upgrade_contract.py::test_090_project_reaches_the_current_structure`(0.9.0 프로젝트가 현재 구조에 도달), `test_upgrade_contract.py::test_first_command_migrates_once`(넘김 없이 올라온 경우 아무 명령 하나 → 이전 완료, 두 번째 실행 변경 0), `test_uncommitted_edits_are_converted_and_carried`·`test_changed_protected_answers_keep_their_bytes`·`test_merge_in_progress_waits_and_converts_after_it_finishes`(위 세 경우), `test_done_marker_over_a_development_ledger_heals_on_a_command_in_the_project`·`test_a_project_left_unconverted_keeps_the_run_pending`(완료 표시 위 남은 옛 구조, 남은 프로젝트의 `pending` 기록), Rust `a_failing_project_is_retried_only_in_itself_and_on_update`(계속 실패하는 프로젝트의 재시도 범위), `test_an_older_inventory_development_base_converts_and_keeps_user_bytes`(옛 목록의 개발 빌드 기록), Rust `a_failed_conversion_of_a_development_base_leaves_the_project_byte_equal`(실패 시 바이트 그대로), `test_read_only_commands_never_convert`(보기만 하는 명령), `test_one_failing_project_leaves_the_others_converted`(실패 프로젝트 하나와 나머지 변환), `test_a_project_without_a_base_and_a_development_provider_record_rebuilds`(다시 만들기와 개발 빌드 Skill 제공 기록), Rust `an_untried_project_converts_on_its_first_command`·`project_upgrade_prunes_nested_reference_directories_after_deletion`, Rust `a_done_marker_over_a_development_base_heals_on_the_next_update`(완료 표시 위 개발 빌드 기록을 `hive update`가 변환), Rust `refresh_never_overwrites_the_stored_kind_and_only_suggests`·`legacy_policy_keeps_an_individual_choice_under_new_names`·`the_first_run_moves_old_settings_files_into_sections_as_they_were`·`the_report_names_each_renamed_and_dropped_chosen_skill`·`a_fresh_render_works_under_a_linked_temporary_folder`·`a_handoff_defers_a_locked_retired_image_to_the_next_run`·`a_host_holding_its_folder_open_gets_a_close_and_retry_hint`·`a_skipped_host_sets_aside_the_older_copy_and_the_next_refresh_puts_it_back`·`test_a_removed_host_is_recorded_and_the_next_command_refreshes_it`·`test_a_locked_host_is_recorded_and_the_next_command_after_unlock_refreshes_it`·`an_individual_choice_follows_the_renames_and_never_gains_a_skill`(저장된 답과 직접 고른 Skill 목록)

## U3 사용자 자료는 버전 붙은 이전 사슬로

- 규칙
  - 사용자 자료 파일마다 `schema_version`
  - 이전은 vN → vN+1 순수 함수 사슬. 한 번 만든 고리는 삭제 금지
  - 고리마다 실제 옛 버전이 만든 고정 견본 파일(`tests/fixtures/state-corpus/<자료 이름>/v<N>/`)
  - 현재보다 새 버전 파일은 건드리지 않고 읽기 전용(알 수 없는 칸 보존). 읽을 수 없는 옛 형식만 `~/hive-backups/`에 백업 뒤 이전
  - 읽을 수 있는 옛 버전 파일(사용자 설정·프로젝트 답 v1, `schema_version` 없는 roster)은 첫 실행에서 다시 쓰지 않고 그대로 둠([ADR-0031](../decisions/ADR-0031-agent-led-restore-and-migration.md)). 남아 있으면 이전을 끝내는 첫 실행의 보고 한 줄(변환·갱신한 것이 있을 때)에 파일 목록과 `hive migration old-formats` 1회 표시, 완료 표시(`~/.hive/migrations/<version>.done`)의 `old_formats`에 목록과 프롬프트. `hive migration old-formats`가 같은 목록과 현재 형식으로 바꿀 때 AI 에이전트에 넣을 프롬프트를 다시 보여 줌. `hive setup` 재실행 때의 v1 → v2 변환은 유지
    - 강제: Rust `upgrade::old_formats::readable_old_files_are_listed_and_current_newer_or_broken_ones_are_not`(목록·프롬프트, 옛 형식 없으면 없음, 절대 경로·계정 이름 미노출), `upgrade::first_run::tests::readable_old_formats_are_listed_once_with_the_prompt_command_and_kept_as_written`(바이트 그대로, 한 번만 표시), `migration::tests::old_formats_lists_kept_files_with_the_agent_prompt_or_says_none_is_left`, 적합성 시험 `test_upgrade_contract.py::test_mixed_version_root_converts_once_and_keeps_newer_files`(첫 실행 보고의 목록·명령과 옛 파일 바이트 유지)
  - 자동 변환 고리가 없는 옛 형식(예: 0.8.0·0.9.0 프로젝트): 옛 구조 남기기 금지. 백업 뒤 사용자 자료(지식·설정 답·사용자 수정)를 보존해 현재 구조로 새로 만듦
    - 방법: 프로젝트의 저장된 답(읽을 수 없으면 폴더 이름으로 만든 최소 답)으로 버려도 되는 폴더에 새 구조를 만들고 합침. 옛 기준 장부와 바이트가 같은 파일(아무도 안 고친 Hive 파일)은 새 바이트, 그 밖의 기존 파일은 사용자 것으로 보고 바이트 유지, 새 구조에만 있는 파일은 추가
    - 강제: `test_upgrade_contract.py::test_090_project_reaches_the_current_structure`(v0.9.0 정식판 실행 파일로 만든 견본 `tests/fixtures/project-predecessors/0.9.0/`)
  - 0.17.0 뒤 깨지는 변경 금지: 모든 형식 변경은 새 고리와 견본으로만
  - 사슬의 출발점: 0.17.0부터 모든 사용자 자료 파일에 `schema_version`과 현재 버전 견본 폴더. 레지스트리의 사용자 자료 항목에 형식 표시가 없으면 `scripts/check-state-registry.py` 실패. 형식 버전이 있는 사용자 자료 항목(`Field`·`PerRecord`)이 견본 종류에도, 견본 미작성 목록(`inventory.json`의 `pending`, 이유 필수)에도 없으면 `scripts/check-schema-corpus.py` 실패
  - 옛 프로그램이 더 새 파일을 읽을 수 있는 자리(넘김 전 갱신 경로, 오래 도는 예약 작업, 훅)는 알 수 없는 칸을 오류 대신 무시
- 이유: 사슬이면 v1 → v9도 같은 코드로 가고, 견본이 있으면 고리마다 증명. 되돌린 사용자(새 → 옛 버전)도 파일 보존
- 강제: `scripts/check-schema-corpus.py`(모든 `schema_version` 값마다 견본 폴더 존재, 이전 함수 목록에서 삭제된 고리 없음, 레지스트리의 형식 버전 사용자 자료마다 견본 종류나 견본 미작성 기록 하나). 적합성 시험 `test_upgrade_contract.py::test_schema_corpus_check_names_unlisted_registry_entries`. Rust 시험 `upgrade::schema_corpus::every_old_user_data_sample_reads_in_this_hive`(모든 옛 견본을 이 판이 읽음). Rust 시험 `upgrade::migration_chain::every_migration_link_gives_the_expected_bytes_and_a_second_run_changes_nothing`(제품의 다시 쓰기 함수로 옛 견본을 이전한 결과가 `tests/fixtures/schema-corpus/<자료 이름>/expected/v<N>/`의 기대 파일과 같고, 이 판이 읽고, 두 번째 실행은 변경 0. 이웃한 두 버전마다 고리 하나나 다시 쓰지 않는 이유(`KEPT_AS_WRITTEN`) 하나 필수, 버전이 하나뿐인 자료는 비교 대상 없음으로 목록 출력). 적합성 시험 `test_upgrade_contract.py::test_mixed_version_root_converts_once_and_keeps_newer_files`(옛 버전과 새 버전 자료가 섞인 사용자 루트와 프로젝트를 명령 한 번으로 변환, 사용자 값과 새 버전 파일의 바이트 유지, 두 번째 실행 변경 0)

## U4 파생·임시 상태는 버려도 되는 것

- 규칙: 파생 상태는 만든 버전과 스키마를 기록. 현재와 다르거나, 읽을 수 없거나, 지문이 맞지 않으면 백업 뒤 격리하고 다시 생성. 막는 동작 금지
- 사용량 모니터는 설정과 파일을 모두 적용한 뒤의 단계이므로, 다시 켜지 못해도 갱신과 설정은 성공(종료 0)이고 확인 못 함 알림만 표시([OV170-345](../research/overhaul/OV170-345.md)). 다른 Hive 명령이 이미 켠 이 버전의 모니터는 성공으로 처리. 사용자가 끄거나 다른 도구가 바꾼 모니터는 덮어쓰기 금지. 자동 새로 고침은 설정 잠금을 얻은 때만 모니터를 교체하고, 갱신은 바쁜 모니터를 최대 2분 대기. 갱신이 강제 종료되어 꺼진 모니터는 끄기 전에 남긴 기록으로 사용자가 끈 모니터와 구분하고, 다음 Hive 명령이나 세션 시작이 자동으로 다시 켬([OV170-349](../research/overhaul/OV170-349.md))(강제: Rust `usage_monitor::interrupted::tests`, Rust `usage_monitor::upgrade::tests::an_automatic_refresh_and_an_update_never_swap_the_monitor_together`·`a_refresh_that_cuts_in_after_the_restart_is_no_changed_choice`·`a_choice_somebody_changed_after_the_restart_is_kept_and_refused`)
- 이유: 다시 만들 수 있는 것을 지키려고 갱신을 멈추면 사용자는 아무것도 얻지 못함
- 강제: 상태 레지스트리 `crates/hive-core/src/state_registry.rs`(모든 상태 경로를 사용자 자료/파생으로 등록)와 시험 `test_upgrade_contract.py::test_every_state_file_is_registered`(코드의 경로 상수 전부의 등록 확인, 정적 검사)와 `test_files_written_by_install_and_setup_are_registered`(실제 설치·사용자 설정·프로젝트 설정 뒤 사용자 루트와 프로젝트 `.hive/`에 미등록 파일이 있으면 실패), `test_upgrade_contract.py::test_damaged_derived_state_is_quarantined`(레지스트리의 파생 항목마다 망가진 바이트를 심고 명령이 종료 0, 보고에 격리 위치). 설계 상세는 [OV170-088](../research/overhaul/OV170-088.md)

## U5 휘발성 운영체제 값 영구 저장 금지

- 규칙: 장치 번호·inode·파일 ID·볼륨 번호·마운트 경로·시간을 파일에 저장 금지. 같은 실행 안 바꿔치기 검사에만 사용. 정체가 필요하면 `~/.hive/identity`의 무작위 루트 ID
- 이유: 운영체제 갱신·재부팅·복원으로 바뀜. macOS에서 진행 기록이 이 이유로 영구 차단
- 강제: 정적 검사 `scripts/check-volatile-identity.py`(`dev()`·`ino()`·`file_index`·`volume_serial_number`·`modified()`·`ctime`, Unix `mtime()`·`atime()`, `created()`·`accessed()`, Win32 `GetFileInformationByHandle`·`nFileIndexHigh`/`Low`·`dwVolumeSerialNumber` 값이 `Serialize` 칸이나 같은 함수 안의 `sha256_digest`·`Sha256::new`/`digest`·`serde_json`·`serde_yaml`·`toml` 쓰기로 흐르면 실패, 허용 목록은 위치와 이유 표). 함수 경계를 넘는 흐름(값을 넘겨받은 도우미가 저장하는 경우)은 미추적

## U6 호스트 연결은 매번 원하는 상태로 다시 맞춤

- 규칙: 갱신마다 호스트 연결(플러그인·Skill·지침 블록)의 원하는 상태를 처음부터 계산해 맞춤(멱등). 거래 기록은 한 실행 안의 충돌 안전용. 다음 실행이 남은 기록을 만나면 보관 뒤 버리고 다시 맞춤. 호스트 하나의 실패는 그 호스트만 보고
- 이유: 남은 기록의 "전/후"를 맞추려는 복구는 조건을 영원히 못 맞추는 막다른 길을 만듦(OV170-085)
- 강제: Rust `user_install::tests::issue_407_defect_5_leftover_journal_without_backup_is_archived_and_reconciled`(백업 기록이 없는 남은 거래 기록을 격리하고 다음 갱신 통과), `test_setup_summary.py::test_a_host_whose_recovery_fails_stays_open_while_the_other_host_completes`(한 호스트 실패를 그 호스트에 한정)
- 백업은 있으나 호스트가 그 뒤 바뀌어 엄격한 보상이 실패하는 경우(ADR-0031, OV170-209)
  - 중단된 갱신의 거래 기록: 백업 폴더를 지우지 않고 `~/.hive/backups/user-install/<호스트>/archived/`로 옮기고 거래 기록은 `~/.hive/quarantine/`로 격리. 백업 내용 자동 재적용 없음
  - 그 백업 폴더에 AI 에이전트 프롬프트 `AGENT-PROMPT.txt`. 그 호스트 결과에 프롬프트·백업 위치 표시, 실패 보고는 그 호스트만
  - 다음 갱신은 평소처럼 Hive 소유 항목을 다시 맞춤(그 전에 자체 백업)
  - 끝난 설치의 명시적 복구(`--recover`) 중 충돌: 백업은 제자리 유지와 프롬프트 추가, 이번 시도의 거래 기록 제거
  - 백업과 지금 상태의 합치기는 CLI가 하지 않고 AI 에이전트 몫
  - 강제: `issue_407_defect_5_compensation_conflict_with_backup_is_archived_with_agent_prompt`, `issue_407_defect_5_unresolved_pending_host_transition_is_no_dead_end`
- CLI 복원 `hive storage backup restore`: 미리 보기·실행 결과에 덮어쓰기로 나중 변경이 사라질 수 있다는 경고와 AI 에이전트 프롬프트(`data.agent_prompt`). "되돌릴 수 없음"류 문구 금지, 덮어쓰기 전 지금 파일 백업 필수. 강제: `backup::tests::issue_407_defect_5_restore_warns_of_overwrites_and_offers_the_agent_prompt`

## U7 갱신 입구 계약 동결

- 규칙: 명령 이름·옵션·넘김 결과 형식 변경 금지. 새 버전은 역사상 모든 넘김 형식 수용. 부모 실행 파일 이름이 Hive로 확인된 뒤 증명이 안 되면 오류 대신 비대화 모드로 스스로 마무리. 이름을 읽기 전에 부모 확인이 실패하면(도우미 시작 실패·시간 초과·프로세스 조회 실패) 옛 Hive 증거가 없으므로 보통 설치로 진행. `install`/`update --apply` JSON의 `data.parent_check`가 결과를 알림: `spawn-failed`·`timeout`(Windows만), `query-failed`, `hive-parent-unproved`, `proven`. 부모가 Hive가 아니거나 확인을 하지 않았으면 칸 없음
- 이유: 옛 프로그램은 사용자 컴퓨터에 영원히 남아 있고 수정 불가
- 넘김 결과 표(OV170-103, 유지관리자 결정 2026-12-15). 모든 넘김 결과는 `update_help::settle` 한 곳을 지나고 동작 이름은 `user_install::HANDOFF_ACTION` 하나
  - Hive 부모로 확인된 넘김은 부모 버전·지문 목록 부재를 실패 사유로 쓰지 않음(`hive-parent-unproved` → 비대화 마무리)
  - 비대화 마무리의 시간 예산에는 넘김 세션과 별개인 연결 상태 사용. Windows에서 부모 확인 세션이 닫혀도 마무리를 "입력 대기"로 끝내지 않음(OV170-113)
  - 갱신·검증 완료: `success`
  - 선택 질문만 남은 경우: `success` + `hive.user-update-complete-pending-input`
  - 필수 설정 없음: `needs-input` + 이어 하기 명령과 도움 링크
  - 충돌·검증 실패: 실패 상태 그대로 + 도움 링크
  - 부모 연결 끊김·시간 부족: `needs-input` + 이어 하기 명령. 결과를 보여 주지 못하는 옛 부모(확인된 Hive 부모)면 미완료 표시도 기록
  - 옛 부모의 비대화 경로(`legacy_noninteractive`)도 다른 넘김처럼 확인된 백업 뒤에만 시작. 백업 실패면 시작 안 함
- 도움 링크: 실패 결과의 `data.help_url`(사이트 `/update/`의 해당 구역, `from`·`to`·`code`·`os`)과 `data.help_fallback_url`(GitHub 사본). 오류 코드와 구역 목록의 정본은 `crates/hive-cli/src/update_help/codes.json`, 사이트는 사본 사용. 옛 부모는 `data`를 보여 준다고 가정하지 않고 같은 링크를 `message`에도 기록
- 미완료 표시 `~/.hive/install/update-unfinished.json`(파생 상태): 옛 부모에게 전달 못 한 실패만 대상 버전·단계·결과 코드·안내 종류로 기록(개인 경로·원문 오류 제외), 원자적 교체, 망가진 표시는 없는 것으로 취급, 이 버전 이상의 갱신 검증 성공 뒤에만 삭제. 다음 실행 안내는 사람 명령의 표준 오류 한 줄(터미널일 때만, JSON·내부 명령 제외, `--version` 표준 출력 그대로)과 세션 시작 훅 한 번. `hive update`의 이 표시 읽기는 설치 뒤 결과 단계에서만
- 넘김 규약 번호: `__complete-user-update`의 기존 인자 4개(`--user-root`·`--interaction`) 유지. 0.17.0부터 부모는 선택 항목 `--protocol 1`을 덧붙이고, 자식은 번호가 없으면 기존 형식으로, 모르는 `--옵션 값` 쌍은 무시. 번호를 보낸 부모는 자식 결과의 `message`·`next_action`·`data.help_url`을 제어 문자·주소 검증 뒤 출력하고, 자식 결과를 못 받으면 스스로 기본 도움 링크 출력
- 강제: 넘김 견본 `tests/fixtures/handoff-forms/<부모 버전 묶음>.json`(인자, 환경, 기대 code·종료 번호, 0.17.0 규약 번호 형식 `e-0.17.0.json` 포함)과 Rust 시험 `upgrade::handoff_forms::every_historical_handoff_form_is_accepted`(인자 해석)와 적합성 시험 `test_upgrade_contract.py::HistoricalHandoffRuns::test_every_historical_handoff_form_runs_to_its_expected_result`(견본마다 설치와 사용자 설정을 마친 임시 루트에서 가짜 Codex·Claude로 명령을 실행해 동작·상태·종료 번호 대조. `--interaction terminal` 형식은 터미널 없이 `needs-input`·`hive.update-input-pending`·종료 2, Linux·macOS에서는 가상 터미널에서 질문마다 기본값으로 답해 기대 결과)와 `test_upgrade_contract.py::test_every_historical_handoff_form_is_listed`. 견본 삭제는 `scripts/check-schema-corpus.py`가 실패 처리. Rust `every_handoff_result_row_is_accepted_by_a_0_16_1_parent`(결과 표의 모든 줄이 0.16.1 부모의 판정 통과), `update_help::tests`(링크·표시·다음 실행 안내)

## U8 실패 격리와 되풀이 안내 금지

- 규칙: 실패는 그 항목만 멈추고 나머지는 계속. 오류의 `next_action`이 방금 실패한 명령과 같으면 안 되고, 오류 문구에 맞지 않은 칸 이름 포함. 모든 `clear`·`reset`·`recover`는 대상 검증 없이(백업 뒤) 동작
- 이유: 같은 명령을 다시 하라는 안내는 사용자를 고리에 가둠
- 강제: `tests/conformance/contracts/test_cli_exit_contract.py`에 `next_action` 비교 추가, `test_upgrade_contract.py::test_escape_commands_work_on_damaged_state`

## U9 검증 비용은 스키마 수에 비례

- 규칙: 출시마다 다음 네 가지만 실행. 스키마가 바뀔 때만 견본 하나 추가
  - (가) 역사상 모든 스키마 견본 → 현재 이전(U3)
  - (나) 가장 오래된 지원 넘김 형식부터 모든 넘김 견본(U7)
  - (다) 무작위로 섞은 옛 견본 묶음(서로 다른 버전의 파일이 한 사용자 루트에 섞인 경우) 이전
  - (라) U1·U3·U5 정적 검사
- 이유: 버전 행렬은 버전이 늘수록 커지지만, 스키마와 넘김 형식은 거의 그대로
- 강제: `.github/workflows/ci.yml`이 `test_upgrade_contract`·`test_static_contracts`를 운영체제마다 실행. Linux는 `conformance` 작업, Windows는 `conformance-windows` 작업(운영체제에 영향 있는 제품 변경일 때만, `platform: full`). macOS는 `ci.yml` 밖: `scripts/mac-local-checks.py`의 `contracts` 단계, 정식판 전 필수(유지관리자 결정 2026-12-23 [로컬 검사](../../.agents/directives/references/local-ci.md), 문구 교체 승인 2026-12-24 [OV170-090](../research/overhaul/OV170-090.md) 5.5). 0.17.0의 대표 칸 행렬(0.10.1·0.11.0·0.13.1·0.16.1 × 3 운영체제, 유지관리자 결정 2026-12-15) 결과로 견본 묶음이 실제 갱신과 같은 결과를 내는지 한 번 대조한 뒤에는 행렬을 출시 관문에서 뺌. 대조 범위는 대표 칸의 묶음 B·C·D이며 묶음 A와 대표 칸 밖 버전은 견본(가)·(나)로만 증명

## 변경 규칙

- 이 계약을 바꾸려면 사용자 승인과 결정 기록 필요
- 새 상태 파일, 새 `schema_version`, 새 넘김 형식을 만드는 PR은 같은 PR에서 레지스트리·견본·호환 표를 함께 갱신
