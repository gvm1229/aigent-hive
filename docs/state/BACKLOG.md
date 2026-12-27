# 후속 목록

> 검토일: 2026-12-23

지금은 하지 않지만 나중에 할 일의 유일한 목록.

- 버전 번호 미지정. 버전에 넣기로 정한 항목은 [PLAN](PLAN.md)으로 옮기고 같은 변경에서 이 표의 줄 삭제
- 일을 뒤로 미루는 PR은 같은 PR에서 한 줄 추가. 끝나거나 버린 항목은 줄 삭제
- 정식판마다 모든 줄을 코드와 대조하고 마지막 확인 날짜 갱신. 완료율 집계 제외

| 할 일 | 종류 | 상태 | 다시 볼 조건 | 마지막 확인 |
| --- | --- | --- | --- | --- |
| 자율 루프: 한 호스트의 낮은 사용량이 다른 호스트의 루프까지 멈추는 계산 수정([근거](../research/overhaul/OV170-045.md)) | 결함 | 시작 가능 | OV170-167 종료 | 2026-12-23 |
| 자율 루프: 사용량 값이 오래되어 하한을 적용하지 못할 때 안내([근거](../research/overhaul/OV170-045.md)) | 결함 | 시작 가능 | OV170-240 실제 확인 종료 | 2026-12-23 |
| Claude 샌드박스 안에서 `hive knowledge retrieve`와 `hive roster models`가 잠금 파일을 쓰지 못해 실패. 뒤의 명령은 원인과 다른 `hive.roster-unsupported` 표시([근거](../research/overhaul/0.17.0-person-checks-results-3.md#따로-본-문제)) | 결함 | 조사 필요 | 0.17.0 정식판 게시. 0.17.1 계획의 후보 | 2026-12-27 |
| 자율 루프: 취소 확인증이 거부되어도 정지는 진행([근거](../research/overhaul/OV170-045.md)) | 결함 | 시작 가능 | `hive loop stop`의 다음 변경 | 2026-12-23 |
| `sync-upstream`: 이름이 특이한 라이선스 파일도 포함([근거](../research/overhaul/OV170-045.md)) | 결함 | 시작 가능 | `LICENSE`·`NOTICE`·`COPYING` 밖 이름의 원본 추가 | 2026-12-23 |
| 새 버전이 쓴 `user-setup.yml`의 모르는 칸을 오류 없이 읽기 전용으로 보존([근거](../research/overhaul/OV170-090.md)) | 결함 | 시작 가능 | 그 파일에 새 칸을 추가하는 PR | 2026-12-23 |
| 세션 잠금: 삭제 직전 재확인, 쓰는 쪽의 소유 재확인, 오류에 잠금 위치 표시([근거](../research/overhaul/OV161-review.md)) | 결함 | 시작 가능 | `session.rs` 잠금 변경 또는 소유자 확인 실패 보고 | 2026-12-23 |
| Discord 결정·완료 알림에 사용자가 고른 언어 적용([근거](../research/overhaul/stage-6-host-guidance.md)) | 결함 | 시작 가능 | Discord 알림의 다음 변경 | 2026-12-23 |
| 작업 폴더 안에서 결과물을 두는 위치 통일([근거](../research/overhaul/OV170-051.md)) | 결함 | 시작 가능 | 작업 폴더 규칙의 다음 변경 | 2026-12-23 |
| 제품 지침에 이전 지시 보존과 충돌 질문 다시 추가([상세](../plans/backlog/steering-0.12.1.md)) | 기능 | 시작 가능 | 0.17.0 정식판 게시 | 2026-12-23 |
| 호스트 지침 파일의 길이와 중복 점검([근거](../research/overhaul/OV170-076.md)) | 기능 | 시작 가능 | `rule_check`의 중복 탐지 범위 확인 | 2026-12-23 |
| 원격보다 뒤처진 체크아웃 알림([근거](../research/overhaul/OV170-076.md)) | 기능 | 시작 가능 | 옛 체크아웃의 지침으로 작업한 사례 | 2026-12-23 |
| 한도 도달 기록(`StopFailure`) 추가([근거](../plans/active/0.17.0-usage-auto.md)) | 기능 | 시작 가능 | 한도 도달 직후 루프가 다시 시작한 사례 | 2026-12-23 |
| 백그라운드 측정: Hive 호스트로 고르지 않은 Codex가 실행 중일 때 측정 건너뛰기([근거](../research/overhaul/OV170-232.md#알려진-한계)) | 기능 | 시작 가능 | 백그라운드 측정의 Codex 실행 판단을 바꾸는 다음 변경 | 2026-12-24 |
| 설정 v1·v2 구분 코드를 한 곳으로 모으기([근거](../research/overhaul/OV170-090.md)) | 정리 | 시작 가능 | 설정 v3 도입 또는 재작성 시작 | 2026-12-23 |
| 프로젝트 파일의 `usage_stop_remaining_percent` 이름에서 "stop" 삭제([근거](../research/overhaul/OV170-302.md)) | 정리 | 시작 가능 | 승인된 `setup-answers.yml`의 바이트 보존 규칙 변경 또는 프로젝트 답안 형식의 새 판 | 2026-12-24 |
| 질문에서 중단된 `hive update`를 다음 명령이 자동으로 마무리([근거](../research/overhaul/OV170-306.md)) | 기능 | 시작 가능 | 0.17.0 정식판 게시. OV170-299와 함께 검토 | 2026-12-25 |
| 갱신 견본 시험을 출시 관문으로 쓰고 대표 칸 행렬 제거([근거](../research/overhaul/OV170-090.md)) | 정리 | 시작 가능 | OV170-090 완료와 0.17.0 정식판 게시 | 2026-12-23 |
| judge와 수신 상자의 확인증 검증 코드 통합([근거](../research/overhaul/OV170-042.md)) | 정리 | 시작 가능 | 확인증 형식 변경 또는 재작성 시작 | 2026-12-23 |
| 소개 사이트: `website/` 삭제와 출시 뒤 사이트 버전 확인 단계 추가([상세](../plans/backlog/website-separate-repo.md)) | 정리 | 시작 가능 | `website/src/`를 쓰는 0.17.0 계획 항목 완료 | 2026-12-23 |
| 병합 전 전체 시험과 여러 PR을 묶어 한 번에 시험한 뒤 병합 | 정리 | 시작 가능 | 0.17.0 정식판 게시. 0.17.1 계획의 후보 | 2026-12-25 |
| 큰 `hive-cli` crate를 여러 crate로 분리 | 정리 | 시작 가능 | 0.17.0 정식판 게시. 0.17.1 계획의 후보 | 2026-12-25 |
| 여러 PR이 함께 고치는 출시 노트 파일 대신 PR마다 변경 기록 조각 파일 사용 | 정리 | 시작 가능 | 0.17.0 정식판 게시. 0.17.1 계획의 후보 | 2026-12-25 |
| 가끔 실패하는 시험 `test_checkpoint_resume_reuses_vectors_and_rejects_corrupt_cache` 수정. 실제 시간 1초 한도 때문에 Linux CI에서 1회 실패 | 결함 | 시작 가능 | 0.17.0 정식판 게시. 0.17.1 계획의 후보 | 2026-12-25 |
| 가끔 실패하는 시험 `test_windows_installer_decodes_native_version_and_restores_encoding` 수정. `develop` 전체 실행 51988888412의 Windows에서 30초 한도를 1회 초과, 재실행 통과. 느린 실행과 멈춤의 구분 필요 | 결함 | 조사 필요 | 0.17.0 정식판 게시. 0.17.1 계획의 후보. 그 전에 다시 실패하면 즉시 | 2026-12-27 |
| Hive Discord 서버 템플릿과 채널 자동 연결([0.17.1 계획](../plans/backlog/0.17.1-discord-server-template.md), [설계](../plans/discord-server-template-design.md)) | 기능 | 결정 대기 | 0.17.0 정식판 게시와 유지관리자의 0.17.1 시작 승인. 설계 결정 6건은 완료, 대상 버전 0.17.1 | 2026-12-26 |
| OV170-417: 지휘 세션이 자율 루프 없이 Discord에 질문을 올리고 이모지 답을 받는 기능(유지관리자 결정 2026-12-28). 지금은 `hive loop ask`만 가능 | 기능 | 시작 가능 | 0.17.0 정식판 게시. 대상 버전 0.17.1 | 2026-12-28 |
| Antigravity 내장 작업자의 제한 허용([0.17.1 계획과 약관 요약](../plans/backlog/0.17.1-antigravity-workers.md)) | 기능 | 결정 대기 | 0.17.0 정식판 게시와 2027-01-05 정책 변경 뒤의 약관 재확인. 대상 버전 0.17.1 | 2026-12-27 |
| 제품 사용자용 시작 가능 항목 계산(`hive plan ready`)과 제품 계획 형식([필요한 것](../research/overhaul/OV170-295.md#제품용에-필요한-것후속)) | 기능 | 결정 대기 | 유지관리자의 제품 계획 형식 결정 | 2026-12-24 |
| Hive 지속 모드([계획](../plans/persistent-mode.md)) | 기능 | 결정 대기 | 0.17.0 정식판 뒤 버전 번호와 시작 승인 | 2026-12-23 |
| 코드베이스 재작성. 옛 판 자료를 제품 코드에서 분리하는 일 포함([계획](../plans/active/solid-rewrite.md), [분리 근거](../research/overhaul/stage-7-review.md)) | 정리 | 결정 대기 | 유지관리자의 시작 순서 답 | 2026-12-23 |
| 완전한 데스크톱 앱 화면([가능성 조사](../facts/ko/hive-desktop-feasibility.md)) | 기능 | 결정 대기 | 버전 계획 편입 결정 | 2026-12-23 |
| 프로젝트 지식은 프로젝트에만 쓰고 전역 지식은 읽기만 하는 선택 기능([상세](../plans/backlog/project-local-global-readonly.md)) | 기능 | 결정 대기 | 유지관리자의 구현 승인 | 2026-12-23 |
| `authorize` 허가증 명령 제거 여부([근거](../plans/active/0.17.0-usage-auto.md)) | 정리 | 결정 대기 | OV170-246 완료 뒤 남은 사용처 | 2026-12-23 |
| 고정 규칙 알림을 차단으로 올릴지 여부([근거](../research/overhaul/OV170-077.md)) | 기능 | 결정 대기 | 정식판 뒤 쌓인 알림 횟수 | 2026-12-23 |
| `knowledge_lock`의 Windows 간헐 실패 재확인([근거](../research/overhaul/OV142-005.md)) | 결함 | 조사 필요 | Windows 부하 반복 시험. 실패 0건이면 삭제 | 2026-12-23 |
| 실제 Windows 작업 스케줄러에서 감시기 갱신 복구 확인([상세](../plans/backlog/monitor-upgrade-recovery.md)) | 외부 확인 | 조사 필요 | 감시기 갱신 실패 재발 또는 격리 Windows 사용 | 2026-12-23 |
| 0.16.1 검토의 소유자 제안 묶음([근거](../research/overhaul/OV161-review.md)) | 정리 | 조사 필요 | 제안마다 현재 코드와 대조 | 2026-12-23 |
| 0.12.0에서 넘어온 실제 호스트 확인 8개([상세](../plans/backlog/0.12.0-deferred-host-acceptance.md)) | 외부 확인 | 외부 대기 | 호스트의 실제 연결·모델·사건 증거 | 2026-12-23 |
| Claude Code의 허용·거부·시간 초과·취소·재개 실제 확인([상세](../plans/backlog/claude-host-acceptance.md)) | 외부 확인 | 외부 대기 | 버전 계획 편입과 실제 세션 실행 | 2026-12-23 |
| 게시자 서명([상세](../plans/backlog/platform-signing.md)) | 외부 확인 | 외부 대기 | 승인된 인증서와 안전한 CI 서명 환경 | 2026-12-23 |
| 윈도우 로컬·맥 로컬 이슈의 실제 확인([상세](../plans/backlog/deferred-os-checks.md)) | 외부 확인 | 외부 대기 | 해당 운영체제 컴퓨터 사용 | 2026-12-23 |
| 밤 갱신 행렬과 CI 실행기 재시도의 실제 동작 확인([행렬](../architecture/update-matrix.md), [CI](../guides/ci-pipeline.md)) | 외부 확인 | 외부 대기 | 0.17.0의 `main` 병합 | 2026-12-23 |

끝난 후보의 기록: [보관 명세](../archive/MANIFEST.md).
