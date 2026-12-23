# Hades 에이전트 작업 폴더 정리

## 요청과 범위

- 요청: 쓰지 않는 에이전트 작업 폴더와 하위 에이전트가 만든 Git 작업 트리(worktree)의 Hades 자동 정리
- 대상: 기존 Hades 정리 엔진(`crates/hive-cli/src/cleanup.rs`)에 새 단계 추가. 별도 정리 체계 없음
- 제외: 기존 팀 레인 작업 트리 규칙(`.hive-lanes/`, `hive/lane-*`) 동작 변경, 실제 PC 경로 대상 실행

## 결정

| 항목 | 결정 |
| --- | --- |
| 표시 기록 | 사용자 루트 `.hive/state/hades-registry.json`의 등록 항목만 삭제 표시로 인정. 이름 규칙·경로 모양으로 추정 없음 |
| 작업 트리 등록 | `hive storage worktree register --path <작업 트리> [--base <브랜치>] [--host <이름>]`. 작업 트리를 만든 Hive 절차나 호스트 세션이 만든 직후 실행. `<repo>/.claude/worktrees/` 아래 호스트 작업 트리도 등록이 있을 때만 대상 |
| 등록 검사 | 절대 경로, 존재하는 연결 작업 트리(본 저장소 제외), Git이 알려 준 저장소와 브랜치 기록 |
| 작업 폴더 등록 | `hive storage scratch register --path <폴더> --plan-item <ID>`, 종료는 `hive storage scratch close --plan-item <ID>`. 종료 전 삭제 없음 |
| 미등록 폴더 | 삭제 없음. `~/hive-workspace/` 아래 미등록 폴더와 등록 저장소의 미등록 작업 트리를 `unregistered` 목록으로 표시 |
| 유휴 기준 | 기본 24시간. `hive storage worktree config --idle-hours <n>`로 변경, 미리 보기 결과에 현재 값 표시 |
| 실행 시점 | 기존 Hades 자동 실행(일반 명령 전), `hive prune --dry-run`(미리 보기), `hive prune --confirm`, `hive storage`(대기 목록) |
| 기록 | 삭제·건너뜀마다 경로·이유·시각을 `.hive/runtime/hades/cleanup-log.jsonl`에 추가. 1 MiB 초과 시 한 번 교체 |

## 작업 트리 삭제 조건

모두 충족할 때만 삭제.

1. 등록 표시 존재, 등록 저장소의 `git worktree list`에 같은 경로 존재
2. 브랜치 끝이 기준 브랜치(등록값, 없으면 `origin/HEAD`·`main`·`develop`)에 병합. 브랜치가 사라졌으면 `HEAD`가 기준 브랜치에서 도달 가능
3. 추적 변경·미추적 파일 없음(`git status --porcelain --untracked-files=all`)
4. 열린 PR 없음(`gh pr list --head <브랜치> --state open`). `gh` 없음·실패·브랜치 이름 불명이면 삭제 없음
5. 현재 프로세스나 살아 있는 어떤 프로세스의 작업 폴더도 아님
6. 마지막 사용(인덱스·`HEAD`·참조 기록·폴더 수정 시각, 등록 시각, 마지막 커밋 중 가장 늦은 값) 뒤 유휴 기준 경과

삭제 방법: `git worktree remove`(강제 옵션 없음) → `git worktree prune` → 병합된 브랜치만 `git branch -d`. 변경이 있거나 병합되지 않은 작업 트리는 보고만 함.

## Windows 사용 중 폴더

- 삭제 실패 시 건너뜀, 등록 항목에 실패 이유·횟수·시각 기록, 다음 실행에서 재시도
- 잠금 강제 해제·프로세스 종료 없음

## 호환성

- 새 파일은 없으면 빈 등록부로 취급. 기존 설치와 기존 정리 규칙 동작 유지
- 새 설정은 기본값(24시간) 보유. 기존 `hive prune`·`hive storage` 결과 필드 유지, 새 필드만 추가
- 상태 등록부(`state_registry.rs`)에 새 경로 등록

## 검증 계획

| 안전 한도 | 결정적 시험 |
| --- | --- |
| 1 표시 기록 | 미등록·이름만 같은 작업 트리 유지 |
| 2 조건 | 미병합·변경·미추적·열린 PR·PR 불명·현재 폴더·유휴 미달 각각 유지, 모두 충족 시 삭제와 브랜치 `-d` |
| 3 작업 폴더 | 미등록 유지·목록 표시, 종료 전 유지, 종료 뒤 삭제 |
| 4 사용 중 | 삭제 실패 주입 시 건너뜀·기록·다음 실행 재시도 |
| 5 기록·미리 보기 | 미리 보기 무변경과 이유 목록, 삭제 기록 파일의 경로·이유 |
| 6 호환 | 등록부 없음·손상 시 기존 정리 정상 동작 |

모든 시험은 임시 폴더와 임시 Git 저장소만 사용.

## 결과

| 안전 한도 | 시험(`crates/hive-cli/src/cleanup/registered_tests.rs`) |
| --- | --- |
| 1 | `limit1_only_a_registered_marker_makes_a_worktree_removable` |
| 2 | `limit2_each_unmet_condition_keeps_the_worktree`, `the_system_probe_sees_a_running_process_working_folder`, `the_idle_time_has_a_default_and_can_be_changed` |
| 3 | `limit3_scratch_folders_need_a_registered_closed_plan_item` |
| 4 | `limit4_a_held_scratch_folder_is_skipped_recorded_and_retried`, `limit4_a_held_worktree_is_skipped_recorded_and_finished_on_the_next_run` |
| 5 | `limit5_preview_explains_everything_and_each_removal_is_logged` |
| 6 | `limit6_a_missing_or_unreadable_registry_changes_nothing_else` |

- 실행: 2026-12-11 Windows 11 Pro, 이 작업 트리의 개발 빌드. 실제 사용자 폴더·실제 저장소 대상 실행 없음
- `cargo fmt`, `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings` 통과
- `cargo test --workspace --all-targets --all-features --locked` 통과(시험 실행 파일 17개, 실패 0)
- `python scripts/test-lanes.py --lane documentation` 통과
- Windows 사용 중 폴더 시험: 삭제 공유를 막은 파일 열기로 실제 `git worktree remove` 실패 재현. Linux·macOS는 읽기 전용 하위 폴더로 같은 실패 재현, 이 PC에서는 미실행이며 CI 결과로 확인
- Git 동작: 폴더 삭제 실패 뒤에도 작업 트리 기록 제거. 대응: 실패 기록이 있는 Hades 시작 삭제의 남은 폴더만 다음 실행에서 마저 삭제
- 미증명: 실제 `gh` 응답(시험은 대체 함수 사용), 다른 사용자 계정 프로세스의 작업 폴더 읽기

## 남은 연결

- 호스트가 자체 작업 트리를 만들 때 자동 등록하는 훅 없음. 지금은 Skill 지침(`team-execution` 조정 참조, Hades 단계)에 따른 등록 명령 실행이 표시 기록 방법
