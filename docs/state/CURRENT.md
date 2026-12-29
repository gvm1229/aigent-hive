# 현재 상태

- 제품 버전: `0.17.0`
- 공개 안정판: `0.16.1`(2026-11-26 출시). 최신 번호 시험판: `0.17.0-test.39`(2026-12-28 공개). 설치판: Windows PC와 맥 모두 `0.17.0-test.39`
- **남은 일의 정본 표**: [0.17.0 상태 점검](../research/overhaul/0.17.0-status-audit-2026-12-26.md)(2026-12-26). 열린 항목마다 에이전트 작업, 34번 확인, 맥, 실제 앱, 유지관리자, 정식판 단계로 구분
- 시험판 37번(커밋 `1b161ddb8`): 전체 실행 52068353621, 빌드 52071900275, 공개 52077798052 성공. 공개판 확인 52079225029와 갱신 행렬 52079317985는 재실행 뒤 통과. Windows PC 설치(2026-12-27 21:09) 종료 0, `hive doctor` 통과, 모니터 교체와 측정 확인([OV170-345](../research/overhaul/OV170-345.md)). 맥 갱신(2026-12-27 22:21) 종료 0, `hive doctor` 통과
- 시험판 38번(커밋 `a407c78e3`): 전체 실행 52112764220, 빌드 52116662706, 공개 52124735699 성공. 공개판 확인 52126465134는 첫 시도에 세 운영체제 통과. 갱신 행렬 52126482772 통과(macOS 작업 두 개 재실행). Windows PC 설치(2026-12-28 00:21) 종료 0, `hive doctor` 통과. 남은 결함은 39번에서 수정([결과](../research/overhaul/0.17.0-person-checks-results-4.md))
- 시험판 39번(커밋 `5b0b68cde`): 전체 실행 52202406508, 빌드 52202452372, 공개 52207446820 성공. 공개판 확인 52208980025와 갱신 행렬 52209580095 통과. Windows PC와 맥 설치(2026-12-28) 종료 0, `hive doctor` 종료 0([결과](../research/overhaul/0.17.0-person-checks-results-6.md))
- **시험판 40번 준비**: 결함 수정은 `develop`에 병합. 프로젝트 지식 공유의 첫 부분(OV170-411)은 마지막 독립 검토, "이 컴퓨터에만 두기"(OV170-428)는 유지관리자의 결정 대기
- 시험판 39번의 내용: #807–#809, #811, #814–#820, #823, #826–#833, #839–#846의 결함 수정, 루프 명령 14개 삭제, 마무리 알림의 세 앱 전달. 이유는 37·38번에서 찾은 결함과 [믿고 맡기기](../plans/active/0.17.0-trusted-workflow.md). 순서는 `develop` 전체 시험과 빌드를 동시에, 그 뒤 공개. 다른 컴퓨터의 같은 프로젝트 연결(#812)은 독립 검토의 결함으로 #850에서 되돌려 40번에서 새 설계로 구현
- 사람 확인: [1–13번](../research/overhaul/0.17.0-person-checks-results.md), [맥 갱신, 19·20번, 6번 재확인](../research/overhaul/0.17.0-person-checks-results-2.md), [맥의 14–17번](../research/overhaul/0.17.0-person-checks-results-3.md), [37·38번](../research/overhaul/0.17.0-person-checks-results-4.md). 18번은 미확인. 1번의 사용량 하한 정지 뒤 재개는 확인 없이 종료
- 시험판 33번(커밋 `01aeb34fd`): 공개판 확인 51860357079와 갱신 행렬 51860403814 통과. 실제 프로젝트 5개의 잘못된 알림 0건(OV170-346), `hive setup --join`이 세 서비스 이름을 인식(OV170-282)
  - 맥(애플 실리콘, macOS 26.5.2): 34·36·37번의 검사 8단계와 실제 갱신 통과. 모니터 교체는 37번에서 확인
- 실제 클라우드 계정 확인: OV170-276에서 세 서비스 확인. Supabase 새 프로젝트 만들기만 실패했고 OV170-358에서 수정. 실제 Supabase 재확인은 승인 대기
- 작업: 단계 7 0.17.0. [활성 계획](PLAN.md), 2026-12-11부터 작업마다 `develop`에서 만든 작업 브랜치([개발 작업 방식](../../.agents/directives/references/development-workflow.md))
- **최우선**(유지관리자 2026-12-20, Decision inbox [#394](https://github.com/gvm1229/aigent-hive/issues/394)): 사용량 감시기 멈춤 수정 OV170-230([#484](https://github.com/gvm1229/aigent-hive/issues/484), PR #486). 0.17.0의 다른 모든 일보다 먼저. 완료 기준은 PR 병합이 아닌 수정이 든 번호 시험판 공개, 유지관리자 PC 설치(백업 먼저), 새 판의 측정 확인까지. 24시간 측정은 유지관리자 결정(2026-12-24)으로 약 21.5시간에서 종료하고 통과 처리(끊김 2회 확인 뒤 스스로 회복), 남은 것은 29번 설치 뒤 `monitoring_verified: true` 확인. 기한 2026-12-27 15:00 KST(06:00Z), 그 주간 초기화를 실제 보호 시험(OV170-053)에 사용. cloud coordinator는 #486 병합 뒤 번호 시험판 공개를 막는 것이 없게 유지. 백그라운드 감시기의 Claude·Antigravity 측정은 원본 부재와 자격 증명 사용 금지로 불가(이유는 #484)
- 현재 요청(2026-12-28 유지관리자): [믿고 맡기기](../plans/active/0.17.0-trusted-workflow.md). 정식판 목표 2027-01-02(한국 시각), 날짜보다 품질 우선. 정식판은 별도 승인 필요
- 시험판 구분: 39번 결함 수정과 `hive loop` 삭제, 40번 맡기기·작업 방식 질문·줄인 orchestrator·Discord 질문(OV170-417), 41번 최종 후보
- 병합: 준비된 PR을 모아 한 번에 push, 전체 시험이 끝날 때까지 다음 push 보류. PR마다 병합 커밋 유지
- 통과 없이 닫은 항목(OV170-008, 367)과 옮긴 항목(OV170-160): [기록](../research/overhaul/0.17.0-closures-2026-12-28.md)
- 현재 위치: `python scripts/check-plan-state.py --summary` 기준. 완료 근거: [OV170-001](../research/overhaul/OV170-001.md)·[자율 루프](../research/overhaul/OV170-loop.md)·[OV170-012](../research/overhaul/OV170-012.md)·[OV170-025](../research/overhaul/OV170-025.md)·[OV170-015](../research/overhaul/OV170-015.md)·[OV170-016](../research/overhaul/OV170-016.md)·[OV170-017](../research/overhaul/OV170-017.md)·[OV170-018](../research/overhaul/OV170-018.md)·[OV170-019](../research/overhaul/OV170-019.md)·[OV170-023](../research/overhaul/OV170-023.md). [0.17.0 인계](../research/overhaul/OV170-handoff-2026-12-14.md)
- **다음 시작점**(2026-12-29): 시험판 40번의 준비와 공개, PC와 맥 확인. [39번 때의 인계 파일](HANDOFF.md). 배경: [지휘 계획](../research/overhaul/OV170-orchestration-2026-12-21.md)
- 2026-12-09 병합: PR #233(setup·갱신이 항상 새 프로젝트 구조), #234(Hades 자동 정리·팀 작업 레인 폴더 정리), #235(Apollon 저장 위치별 알림, `remember --scope`·프로젝트 collection 저장·기록 안 함 알림, 제품 규칙 지침 이전). [프로젝트 맞추기](../plans/active/0.17.0-project-sync.md)·[하위 기능 호출 안내](../archive/plans/0.17.0-subfunction-notices.md)에 기록
- 2026-12-18 병합: 작업별 기록은 [활성 계획](PLAN.md)의 조각과 Git 기록
- 2026-12-18 감사 결함 수정: [업데이트 경로 감사 계획](../plans/active/0.17.0-update-path-audit.md)
- 2026-12-18부터 운영: PC가 꺼진 동안 cloud coordinator가 검토·병합·공유 문서 담당(실행 기록 [#390](https://github.com/gvm1229/aigent-hive/issues/390), [Decision inbox #394](https://github.com/gvm1229/aigent-hive/issues/394), [질문 #395](https://github.com/gvm1229/aigent-hive/issues/395)). 작업은 이슈 하나당 세션 하나: cloud는 `cloud-worker`, PC는 `local-task` 이슈
- [0.16.1 종료 상태](../archive/state/0.16.1-closeout.md) 보존

## 생성된 구현·수용 항목

- 항목별 상태: [활성 계획](PLAN.md)의 조각이 정본. 집계와 열린 항목은 `python scripts/check-plan-state.py --summary`로 출력
