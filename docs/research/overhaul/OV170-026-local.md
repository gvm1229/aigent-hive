# OV170-026 local 인계 — 이 PC 실제 설치 채택 확인

- 작성: 2026-11-29 cloud 세션. 필요 조건: 채택 흐름을 담은 0.17.0 시험판 빌드
- 금지: `claude -p`, 공급자 API 호출, 백업 없는 사용자 파일 삭제, 전역 호스트 설정 직접 수정

## 단계

1. 현재 설치 기록 보존: `~/.hive/install/*.json`, `~/.hive/config/projects.yml`를 `tests/work/` 밖 임시 폴더에 복사
2. `hive install --scope user --hosts <host> --dry-run`: 결과 코드 확인
   - `hive.user-install-dry-run-adoption-planned`이면 `data.adoption.left_in_place` 목록 기록
   - `hive.user-install-dry-run-complete`이면 이미 인증된 설치(채택 불필요)로 기록
   - `hive.user-install-dry-run-preserving-reinstall-planned`이면 채택 불가 이유를 `hive doctor` 출력과 함께 기록
3. 채택 계획이면 `--apply` 실행 뒤 코드 `hive.user-install-complete-after-adoption`, `left_in_place` 파일 바이트 유지, `projects.yml` 바이트 유지 확인
4. `hive project registry rebuild --scan <코드 폴더> --user-root ~`로 미리 보기, 실제 프로젝트 목록과 비교. 빠진 프로젝트가 있으면 `--confirm <digest>`로 추가하고 `hive-backups/registry-rebuild-*` 사본 확인
5. Claude·Codex 새 세션에서 Hive Skill 목록 표시 확인

## 결과 기록

- 통과하면 [OV170-026](OV170-026.md)과 계획 항목을 `complete`로
- 실패하면 `agent-owned`로 되돌리고 명령 출력과 기록 파일 사본 첨부
