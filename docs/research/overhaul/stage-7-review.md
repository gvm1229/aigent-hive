# 단계 7 검토 — 0.17.0 자율 반복·하위 기능 역할 재배치·프로젝트 맞추기

- 기준일: 2026-11-29, 대상: `834df5cb..31b8963d`(PR [#114](https://github.com/gvm1229/aigent-hive/pull/114)·[#115](https://github.com/gvm1229/aigent-hive/pull/115))
- 절차 누락: 두 PR 모두 병합 직전 검토 없이 develop에 병합. 유지관리자 질문(2026-11-29)으로 발견, 병합 뒤 사후 검토로 대체하고 다음 번호 시험판(test.4) 공개를 수정 완료까지 보류
- 검토자: Fable 5.2 일반 하위 에이전트, 기본 수준·수준 지정 없음. 이 세션에 advisor 하위 에이전트 없음, [위임 지침](../../../.agents/directives/references/agent-delegation.md#review-and-release)의 대체 경로. 읽기 전용, Windows 11 이 PC
- 요청에 포함한 유지관리자 원문(2026-11-12): "This code base is yours. What it's for and how it's built are your call, and you'll keep building on it. If you think that editing something big would contribute to the goal, then you are free to point that out and delegate tasks."
- 판정: REQUEST CHANGES. 차단 2건(F1 승인 경계, F2 0.16.x roster 호환)
- 수정 계획: [단계 7 검토 수정](../../archive/plans/0.17.0-review-fixes.md)
- 수정 뒤 재검토: [OV170-045](OV170-045.md), REQUEST CHANGES 지적 처리 기록

## 지적과 처리

| ID | 지적 | 처리 |
| --- | --- | --- |
| F1 | 자동 맞추기가 `support_files`를 3자 비교 없이 통째로 교체. `approved-skills.yml`(동의 보호)·`setup-answers.yml`·`knowledge-scope.yml`이 승인 없이 바뀔 수 있는 경로, 부정 시험 부재(`sync.rs:592-620`). 실제 바이트 변경 사례는 미재현 | [OV170-037](OV170-037.md) |
| F2 | 0.16.x roster의 `provider = "gemini"` 역할·기본값이 `Roster::load` 전체 실패, 업데이트 뒤 `hive msg`·summon 불가(`roster.rs:131-139`) | [OV170-038](OV170-038.md) |
| F3 | 세션 시작 훅이 복구 필요·설정 오류·장부 인증 실패를 모두 침묵(`sync.rs:666`) | [OV170-039](OV170-039.md) |
| F4 | 0.16.x 프로젝트에 없는 `project.toml`을 고치라는 안내가 세션마다 반복, `schema_version` 누락 시 파싱 오류가 침묵 | [OV170-039](OV170-039.md) |
| F5 | `-test.N`을 버린 버전 비교로 시험판끼리·시험판→정식 자동 맞추기 생략, `--check`는 일치로 답함(`sync.rs:95-128`) | [OV170-040](OV170-040.md) |
| F6 | `--check`가 실제 관리 파일 지문 미계산, 파일만 바뀐 커밋도 통과(`sync.rs:494-523`) | [OV170-041](OV170-041.md) |
| F7 | `project.toml`의 `deny_unknown_fields`로 앞으로 추가할 구역을 옛 0.17.x가 파싱 오류 처리 | [OV170-041](OV170-041.md) |
| F8 | 자율 반복의 `--cancel-receipt`·`--receipts`를 내용 검증 없이 신뢰(`autonomous_loop.rs:294-359`(당시 줄)) | [OV170-042](OV170-042.md) |
| F9 | 사용량 하한이 호스트 보고값에만 의존, 시간 예산 초과 뒤 `Continued` 수용 | [OV170-042](OV170-042.md) |
| F10 | 브라우저 차단 층: 제거 경로의 되돌리기 부재, 선택 변경 뒤 지침·차단 충돌, 되돌리기 기록에 `settings.json` 원문 전체 사본 | [OV170-043](OV170-043.md) |
| F11 | git 실패 시 맞추기 진행, lock 두 파일 신규 생성 무안내, 하위 폴더 세션 미탐지, `hive loop start`의 `.hive/` 신규 생성, 자율 반복 중간 실패 뒤 이름 잠김, 상류 동기화의 무제한 가져오기, `HIVE_PROJECT_SYNC` 안내 부재 | [OV170-044](OV170-044.md) |

## 구조 제안과 처리

| ID | 제안 | 처리 |
| --- | --- | --- |
| A1 | `project.lock`을 유일한 영수증으로, `project-base.json` 흡수 또는 실제 파일 상태 기록 | OV170-036 결정 자료로 연결 |
| A2 | 자동 적용 판정을 `UpgradePlan`의 경로별 보호 등급과 `auto_applicable()` 하나로 통일 | [OV170-037](OV170-037.md)의 구현 방식으로 채택 |
| A3 | 훅 결과 코드별 "조용히·한 번만·매번" 표와 `.hive/runtime/` 마지막 안내 상태 | OV170-039의 구현 방식으로 채택 |
| A4 | 자율 반복·judge·수신 상자의 확인증 검증기를 `hive-core` 하나로 | OV170-042에서 자율 반복부터 적용, 나머지 이전은 0.17.0 뒤 후속 |
| A5 | statusline·browser deny의 호스트 설정 편집을 "호스트 설정 소유 장부" 하나로 | OV170-043의 범위로 채택 |
| A6 | 제한 제공자는 "설정은 관대하게 읽고 보낼 때 거부" 원칙을 roster·hook·flow에 공통 적용 | OV170-038의 원칙으로 채택 |
| A7 | `user_install.rs`·`project_upgrade.rs`·`hive-render/src/lib.rs`의 동결 판 자료를 생성 코드나 자료 crate로 분리 | 0.17.0 뒤 후속 후보로 보류, 출시 범위 밖 |

## 검토자 확인 범위

- 확인: `.hive/` 없는 폴더·사용자 루트·Hive 소스 저장소의 쓰기 0건, `agy` 호출이 설치 관리·버전 확인뿐, 루프 이름 경로 탈출 차단, 브라우저 차단의 미리 보기 지문·백업 순서, 미완료 설정 정리의 설정 파일 보존, 한국어 0.16.1 Skill 인증의 동결 바이트 파생, `autonomous-workflow`의 승인 경계 유지
- 실행: `cargo test -p hive-cli project_upgrade::sync`(출력 끝부분만 확인, 통과로 추정)
- 미확인: 실제 Claude·Codex 세션의 훅 동작(OV170-031 local), 전체 `cargo test`·`pytest tests/conformance`, 압축 배치 프로젝트의 sync 경로, 0.16.x 설치에서 0.17.0 실제 갱신의 세부
