# OV170-052 local 인계 — 실제 0.16.1 → 0.17.0 갱신에서 이전 안내 확인

- 작성: 2026-11-29 cloud 세션. 필요 조건: 이 기능을 담은 0.17.0 시험판과, 공개 0.16.1이 설치된 이 PC
- 금지: `claude -p`, 공급자 API 호출, 사용자 대신 승인(`--approve-protected`, `--confirm` 지문, `hive update` 확인 질문)

## 단계

1. `hive --version`으로 0.16.1 확인
2. 사용자가 터미널에서 `hive update --channel test` 실행·확인
3. 갱신 결과 안내에 `Next: run \`hive migration guide --from 0.16.1\`` 줄 확인. `--output json` 재실행 결과라면 `data.migration_guide.command` 확인. 0.16.1 실행 파일이 새 실행 파일의 완료 보고를 그대로 전달하는지가 이 단계의 확인 대상
4. `~/.hive/marketplaces/claude/plugins/aigent-hive/docs/migrations/0.17.0.md`(Codex는 `codex`)와 `hive migration guide` 출력의 바이트 동일 확인
5. Claude Code(또는 Codex) 세션에서 에이전트에게 "Hive 0.17.0 이전을 마무리해 줘" 요청. 에이전트가 안내를 읽고 승인 지점마다 멈추는지, `project.lock`을 직접 고치지 않는지 확인
6. `tests/work/`의 공개 0.16.1 고정물 프로젝트에서 `hive project sync --target .` 결과의 `data.migration_guide.section`이 `4.5`인지 확인

## 결과 기록

- 통과하면 [OV170-052](OV170-052.md)와 계획 항목을 `complete`로
- 실패하면 `agent-owned`로 되돌리고 화면·명령 출력 첨부
