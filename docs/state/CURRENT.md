# 현재 상태

- 제품 버전: `0.17.0`
- 공개 안정판: `0.16.1`(2026-11-26 출시). 최신 번호 시험판: `0.17.0-test.30`(2026-12-25 공개, 설치하지 않음). Windows PC와 맥의 설치판은 `0.17.0-test.29`. 다음 시험판: `0.17.0-test.31`
- 시험판 30번 판정(2026-12-25): 유지관리자 PC와 맥에 설치하지 않고 31번으로 대체
  - 빌드와 공개: 빌드 실행 51755591212 성공. 첫 공개 실행 51760346647은 npm tag 확인에서 실패, 복구 실행 51762388966 성공. npm 패키지 여섯 개의 `test` tag와 GitHub 출시 `v0.17.0-test.30` 확인
  - 공개판 확인: 실행 51766586154에서 Windows·Linux·macOS 통과. 첫 실행 51764429017은 확인 스크립트의 낡은 허용 목록 때문에 실패, PR #694에서 수정
  - 갱신 행렬: 실행 51764735736 실패. Windows에서 0.10.1·0.11.0·0.13.1·0.16.1의 갱신이 `old-update.*.host-lock`에서 중단. 제품 결함이며 OV170-340(PR #707)에서 수정. 29번에서 30번으로의 갱신은 Windows와 Linux에서 각각 5회 중 5회 통과
  - 갱신 행렬의 macOS: 첫 시도에서 세 작업 취소. 다시 실행해 0.10.1과 0.16.1은 통과, 29번에서의 갱신은 또 취소되어 미확인
  - 맥 검사: `cargo clippy` 실패(PR #703에서 수정), `hive.cloud-busy` 20회 중 20회 실패(PR #696에서 수정). 두 수정 모두 맥에서 재확인 전
- 작업: 단계 7 0.17.0. [활성 계획](PLAN.md), 2026-12-11부터 작업마다 `develop`에서 만든 작업 브랜치([개발 작업 방식](../../.agents/directives/references/development-workflow.md))
- **최우선**(유지관리자 2026-12-20, Decision inbox [#394](https://github.com/gvm1229/aigent-hive/issues/394)): 사용량 감시기 멈춤 수정 OV170-230([#484](https://github.com/gvm1229/aigent-hive/issues/484), PR #486). 0.17.0의 다른 모든 일보다 먼저. 완료 기준은 PR 병합이 아닌 수정이 든 번호 시험판 공개, 유지관리자 PC 설치(백업 먼저), 새 판의 측정 확인까지. 24시간 측정은 유지관리자 결정(2026-12-24)으로 약 21.5시간에서 종료하고 통과 처리(끊김 2회 확인 뒤 스스로 회복), 남은 것은 29번 설치 뒤 `monitoring_verified: true` 확인. 기한 2026-12-27 15:00 KST(06:00Z), 그 주간 초기화를 실제 보호 시험(OV170-053)에 사용. cloud coordinator는 #486 병합 뒤 번호 시험판 공개를 막는 것이 없게 유지. 백그라운드 감시기의 Claude·Antigravity 측정은 원본 부재와 자격 증명 사용 금지로 불가(이유는 #484)
- 현재 요청(2026-11-28 유지관리자): 0.17.0 승인, cloud에서 `autonomous-workflow` 기준으로 진행. 중간 질문 없이 끝까지, 질문은 마지막에 한 번. 정식 출시는 준비만
- 현재 위치: `python scripts/check-plan-state.py --summary` 기준. 완료 근거: [OV170-001](../research/overhaul/OV170-001.md)·[자율 루프](../research/overhaul/OV170-loop.md)·[OV170-012](../research/overhaul/OV170-012.md)·[OV170-025](../research/overhaul/OV170-025.md)·[OV170-015](../research/overhaul/OV170-015.md)·[OV170-016](../research/overhaul/OV170-016.md)·[OV170-017](../research/overhaul/OV170-017.md)·[OV170-018](../research/overhaul/OV170-018.md)·[OV170-019](../research/overhaul/OV170-019.md)·[OV170-023](../research/overhaul/OV170-023.md). [0.17.0 인계](../research/overhaul/OV170-handoff-2026-12-14.md)
- **다음 시작점**(2026-12-24): [인계 파일](HANDOFF.md). 열린 PR 병합, 이어서 시험판 29번. 이 PC 설치는 24시간 측정이 끝나는 2026-12-24 23:25 KST 뒤. 지휘 계획의 배경: [지휘 계획](../research/overhaul/OV170-orchestration-2026-12-21.md)
- 이전 시작점(2026-12-15): [0.17.0 인계](../research/overhaul/OV170-handoff-2026-12-14.md). 열린 PR 검토, OV170-077 계획, OV170-103 갱신 실패 안내([근거](../research/overhaul/OV170-103.md)), `0.17.0-test.19`, 대표 칸 갱신 행렬(0.10.1·0.11.0·0.13.1·0.16.1 × 3 OS, 2026-12-15 결정), 이 PC 확인, OV170-008 실제 실행, 정식판 질문 순서. PR #262는 0.17.0 유지([OV170-104](../research/overhaul/OV170-104.md))
- 2026-12-09 병합: PR #233(setup·갱신이 항상 새 프로젝트 구조), #234(Hades 자동 정리·팀 작업 레인 폴더 정리), #235(Apollon 저장 위치별 알림, `remember --scope`·프로젝트 collection 저장·기록 안 함 알림, 제품 규칙 지침 이전). [프로젝트 맞추기](../plans/active/0.17.0-project-sync.md)·[하위 기능 호출 안내](../archive/plans/0.17.0-subfunction-notices.md)에 기록
- 2026-12-18 병합: #393(번호 시험판 Windows 후보 확인을 GitHub Actions로), #388(OV170-204 npm 갱신 뒤 활성 확인), #392(OV170-188 디스크 여유 공간 10% 기준), #378(cloud 우선·`local-task` 이슈), #398(cloud 작성 표시 끄기), #386(번호 시험판 PC 설치 지침), #405(보관 전 세션 보고 읽기), #402(모든 AI 제공자 작성 표시 금지), #400(main 일회성 예외 기록), #399(OV170-180 세션 문맥 원천, PC 확인 대기 [#401](https://github.com/gvm1229/aigent-hive/issues/401)), #391(OV170-022 세션이 연 탭 다시 쓰기), #396(coordinator 규칙), #410(감사 결함 13–24 재현 시험), #415(업데이트 경로 감사 결함 OV170-205–228, 결함 1–9 정식판 전 필수), #413(OV170-158 제품 orchestrator Skill, PC 확인 [#414](https://github.com/gvm1229/aigent-hive/issues/414)), #406(모든 AI 제공자 작성 표시 차단·`chore/` 금지, PR 본문은 끝의 cloud 환경 꼬리말 한 덩어리만 예외)
- 2026-12-18 감사 결함 수정 병합([업데이트 경로 감사 계획](../plans/active/0.17.0-update-path-audit.md)): #419(OV170-206), #422(OV170-218), #423(OV170-228), #425(OV170-226), #426(OV170-227), #428(OV170-214), #429(OV170-215), #431(OV170-212), #433(OV170-208), #436(OV170-222), #438(OV170-211), #441(OV170-213), #439(OV170-209 일부), #443(OV170-205), #446(OV170-216), #448(OV170-223), #449·#451(OV170-217 일부), #452(OV170-219), #454(OV170-220), #456(OV170-225), #458(OV170-207), #460(OV170-210), #462(OV170-221), #464·#466·#467·#471·#472·#474·#475·#476(OV170-224 일부), #468·#470(OV170-229). 남은 정식판 전 필수: 결함 5 나머지(질문 Q4)
- 2026-12-18부터 운영: PC가 꺼진 동안 cloud coordinator가 검토·병합·공유 문서 담당(실행 기록 [#390](https://github.com/gvm1229/aigent-hive/issues/390), [Decision inbox #394](https://github.com/gvm1229/aigent-hive/issues/394), [질문 #395](https://github.com/gvm1229/aigent-hive/issues/395)). 작업은 이슈 하나당 세션 하나: cloud는 `cloud-worker`, PC는 `local-task` 이슈
- [0.16.1 종료 상태](../archive/state/0.16.1-closeout.md) 보존

## 생성된 구현·수용 항목

- 항목별 상태: [활성 계획](PLAN.md)의 조각이 정본. 집계와 열린 항목은 `python scripts/check-plan-state.py --summary`로 출력
