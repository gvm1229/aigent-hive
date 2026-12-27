# Synthetic fixtures

이 디렉터리에는 실제 사용자 데이터가 없는 소비자 프로젝트 fixture와 normalized expected output만 저장.

Live setup/render test는 `tests/work/`의 disposable directory에서 실행.

- `setup/`: deterministic setup, ownership, role과 consent
- `knowledge/`: synthetic Raw revisions와 prepared Wiki drafts
- `skills/`: Skill routing·prompt refinement·projection fixture
- `run/`: role·run lifecycle fixture
- `judge/`: Judge package·assignment·verdict fixture
- `usage/`: native·fallback usage sensor fixture
- `release/`: migration·platform signer·versioned release fixture
- `native-orchestration/`: host capability fixture
- `codex-hooks/`: Codex 0.180.0이 격리 폴더에서 답한 `hooks/list`(OV170-402). 경로만 `C:\\fixture`로 변경
- `managed-blocks/`: 공개 실행 파일이 쓴 Hive 사용자 지침 블록과 앞뒤 사용자 글
- `project-predecessors/0.15.3/pages/`: 태그 `v0.15.3`의 `.hive/.gitignore`·`README.md`·`team/roles/README.md` 바이트(OV170-313)
