# Antigravity 호환성 작업 계획 (`feature/antigravity-compatibility`)

- 기준일: 2026-12-12
- 대상 표면: Antigravity 2.0(채팅/앱), `agy` CLI, Antigravity IDE
- 약관 경계: `OV170-028`의 제3자 자동 위임·반복 실행·CodexBar 읽기 금지는 그대로 유지(Antigravity용 `Stop` 재호출 훅 추가 안 함)

## 작업 범위

1. **Antigravity 플러그인 훅(`hooks.json`) 및 CLI 어댑터**
   - `harness/plugins/aigent-hive/hooks.json`: `SessionStart`, `PreInvocation`, `PreToolUse` 등록
   - `project_upgrade/sync.rs`, `knowledge/prompt_context.rs`, `knowledge/rule_reminder.rs`, `workspace/hooks.rs`, `policy/native.rs`, `policy/configure.rs`, `usage_guard_tools.rs`에 Antigravity JSON 입출력 및 도구 이름(`write_file`, `edit_file`, `write_to_file`, `replace_file_content`, `multi_replace_file_content`, `run_command`, `ask_question`) 지원
   - `user_install.rs`, `host_state.rs`, `agy-stub.py`에 `hooks.json`·로고·`bin/hive-antigravity-usage-capture` 포함
   - 로컬 `agy 1.5.21` 격리 검증 후 반영
2. **핵심 Rust 호환성 수정**
   - 버전 상한 `<2.0.0` → `<3.0.0` (`user_install.rs`, `usage_control/antigravity.rs`, `preferences.rs`)
   - `user_directives.rs` 및 `user_install.rs`: `ask_question` 추가, `.agents/skills/` 프로젝트 Skill 경로 반영, 훅 안내 문구 갱신
   - `hive-render`: compact 레이아웃에서 `antigravity` 주 호스트의 `GEMINI.md` 보존 및 플러그인 Skill 전달 허용
   - `usage_control`: 5시간 한도 일관성, `manual.rs` 저장값 읽기, `fallback-install` 오안내 제거, Discord 복구 안내 보완
3. **프로덕션 하네스 및 검증·문서**
   - `harness/skills/`, `harness/directives/`, `harness/plugins/aigent-hive/`, `harness/template/`, `.agents/skills/autonomous-workflow/` 정비 후 `scripts/sync-user-plugin.py` 실행
   - `scripts/`(`update-matrix/structure.py`, `qualify-real-host-clients.py`, `qualify-local-hosts.py`, `test_artifacts.py`, `check-release-version.sh`), 적합성 테스트 및 구식 문서 갱신
