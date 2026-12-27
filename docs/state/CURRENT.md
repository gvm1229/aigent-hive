# 현재 상태

- 제품 버전: `0.17.0`
- 공개 안정판: `0.16.1`(2026-11-26 출시). 최신 번호 시험판: `0.17.0-test.37`(2026-12-27 공개). 설치판: Windows PC `0.17.0-test.37`, 맥 `0.17.0-test.36`
- **남은 일의 정본 표**: [0.17.0 상태 점검](../research/overhaul/0.17.0-status-audit-2026-12-26.md)(2026-12-26). 열린 항목마다 에이전트 작업, 34번 확인, 맥, 실제 앱, 유지관리자, 정식판 단계로 구분
- 시험판 34번(커밋 `8fa8ee6f3`): 갱신 행렬 51975013194의 macOS 두 칸 실패, OV170-374에서 수정. 35번(커밋 `27dc4545b`): 갱신 행렬 52004383399 통과
- 시험판 36번(커밋 `f62c661bf`): 전체 실행 52026685258, 빌드 52029505996, 공개 52033916134 성공. 공개판 확인 52035392064와 갱신 행렬 52035408619는 재실행 뒤 통과
- 시험판 37번(커밋 `1b161ddb8`): 전체 실행 52068353621, 빌드 52071900275, 공개 52077798052 성공. 공개판 확인 52079225029와 갱신 행렬 52079317985는 재실행 뒤 통과. Windows PC 설치(2026-12-27 21:09) 종료 0, `hive doctor` 통과, 모니터 교체와 측정 확인([OV170-345](../research/overhaul/OV170-345.md)). 맥 확인은 진행 중, 결과 없음
- **시험판 38번 준비**: 37번 확인에서 찾은 결함의 수정 OV170-388–394(#793, #794, #796–#798, #801, #802). OV170-395는 병합 대기, 병합 뒤 제품 지문 갱신. `develop` 전체 실행 52105055455(`3987d3032`)는 옛 시험 2개만 실패, #799에서 수정. 그 뒤 커밋의 전체 통과 기록은 아직 없음
- 사람 확인: [1–13번](../research/overhaul/0.17.0-person-checks-results.md), [맥 갱신, 19·20번, 6번 재확인](../research/overhaul/0.17.0-person-checks-results-2.md), [맥의 14–17번](../research/overhaul/0.17.0-person-checks-results-3.md). 18번, 21번, 16번의 앱 제목, 1번의 사용량 하한 정지 뒤 재개는 미확인
- 시험판 33번(커밋 `01aeb34fd`): 공개판 확인 51860357079와 갱신 행렬 51860403814 통과. 실제 프로젝트 5개의 잘못된 알림 0건(OV170-346), `hive setup --join`이 세 서비스 이름을 인식(OV170-282)
  - 맥(애플 실리콘, macOS 26.5.2): 34번과 36번의 검사 8단계와 실제 갱신 통과. 모니터 교체는 미확인
- 시험판 32번: 공개판 확인 실패로 설치하지 않고 33번으로 대체(OV170-352). 31번과 32번의 실행 번호는 [업그레이드 계획](../plans/active/0.17.0-upgrade-closure.md)의 OV170-089
- 실제 클라우드 계정 확인: OV170-276에서 세 서비스 확인. Supabase 새 프로젝트 만들기만 실패했고 OV170-358에서 수정. 실제 Supabase 재확인은 승인 대기
- 작업: 단계 7 0.17.0. [활성 계획](PLAN.md), 2026-12-11부터 작업마다 `develop`에서 만든 작업 브랜치([개발 작업 방식](../../.agents/directives/references/development-workflow.md))
- **최우선**(유지관리자 2026-12-20, Decision inbox [#394](https://github.com/gvm1229/aigent-hive/issues/394)): 사용량 감시기 멈춤 수정 OV170-230([#484](https://github.com/gvm1229/aigent-hive/issues/484), PR #486). 0.17.0의 다른 모든 일보다 먼저. 완료 기준은 PR 병합이 아닌 수정이 든 번호 시험판 공개, 유지관리자 PC 설치(백업 먼저), 새 판의 측정 확인까지. 24시간 측정은 유지관리자 결정(2026-12-24)으로 약 21.5시간에서 종료하고 통과 처리(끊김 2회 확인 뒤 스스로 회복), 남은 것은 29번 설치 뒤 `monitoring_verified: true` 확인. 기한 2026-12-27 15:00 KST(06:00Z), 그 주간 초기화를 실제 보호 시험(OV170-053)에 사용. cloud coordinator는 #486 병합 뒤 번호 시험판 공개를 막는 것이 없게 유지. 백그라운드 감시기의 Claude·Antigravity 측정은 원본 부재와 자격 증명 사용 금지로 불가(이유는 #484)
- 현재 요청(2026-11-28 유지관리자): 0.17.0 승인, cloud에서 `autonomous-workflow` 기준으로 진행. 중간 질문 없이 끝까지, 질문은 마지막에 한 번. 정식 출시는 준비만
- 현재 위치: `python scripts/check-plan-state.py --summary` 기준. 완료 근거: [OV170-001](../research/overhaul/OV170-001.md)·[자율 루프](../research/overhaul/OV170-loop.md)·[OV170-012](../research/overhaul/OV170-012.md)·[OV170-025](../research/overhaul/OV170-025.md)·[OV170-015](../research/overhaul/OV170-015.md)·[OV170-016](../research/overhaul/OV170-016.md)·[OV170-017](../research/overhaul/OV170-017.md)·[OV170-018](../research/overhaul/OV170-018.md)·[OV170-019](../research/overhaul/OV170-019.md)·[OV170-023](../research/overhaul/OV170-023.md). [0.17.0 인계](../research/overhaul/OV170-handoff-2026-12-14.md)
- **다음 시작점**(2026-12-27): [인계 파일](HANDOFF.md). 시험판 38번의 빌드와 공개, PC와 맥 확인. 지휘 계획의 배경: [지휘 계획](../research/overhaul/OV170-orchestration-2026-12-21.md)
- 이전 시작점(2026-12-15): [0.17.0 인계](../research/overhaul/OV170-handoff-2026-12-14.md). 열린 PR 검토, OV170-077 계획, OV170-103 갱신 실패 안내([근거](../research/overhaul/OV170-103.md)), `0.17.0-test.19`, 대표 칸 갱신 행렬(0.10.1·0.11.0·0.13.1·0.16.1 × 3 OS, 2026-12-15 결정), 이 PC 확인, OV170-008 실제 실행, 정식판 질문 순서. PR #262는 0.17.0 유지([OV170-104](../research/overhaul/OV170-104.md))
- 2026-12-09 병합: PR #233(setup·갱신이 항상 새 프로젝트 구조), #234(Hades 자동 정리·팀 작업 레인 폴더 정리), #235(Apollon 저장 위치별 알림, `remember --scope`·프로젝트 collection 저장·기록 안 함 알림, 제품 규칙 지침 이전). [프로젝트 맞추기](../plans/active/0.17.0-project-sync.md)·[하위 기능 호출 안내](../archive/plans/0.17.0-subfunction-notices.md)에 기록
- 2026-12-18 병합: #393(번호 시험판 Windows 후보 확인을 GitHub Actions로), #388(OV170-204 npm 갱신 뒤 활성 확인), #392(OV170-188 디스크 여유 공간 10% 기준), #378(cloud 우선·`local-task` 이슈), #398(cloud 작성 표시 끄기), #386(번호 시험판 PC 설치 지침), #405(보관 전 세션 보고 읽기), #402(모든 AI 제공자 작성 표시 금지), #400(main 일회성 예외 기록), #399(OV170-180 세션 문맥 원천, PC 확인 대기 [#401](https://github.com/gvm1229/aigent-hive/issues/401)), #391(OV170-022 세션이 연 탭 다시 쓰기), #396(coordinator 규칙), #410(감사 결함 13–24 재현 시험), #415(업데이트 경로 감사 결함 OV170-205–228, 결함 1–9 정식판 전 필수), #413(OV170-158 제품 orchestrator Skill, PC 확인 [#414](https://github.com/gvm1229/aigent-hive/issues/414)), #406(모든 AI 제공자 작성 표시 차단·`chore/` 금지, PR 본문은 끝의 cloud 환경 꼬리말 한 덩어리만 예외)
- 2026-12-18 감사 결함 수정 병합([업데이트 경로 감사 계획](../plans/active/0.17.0-update-path-audit.md)): #419(OV170-206), #422(OV170-218), #423(OV170-228), #425(OV170-226), #426(OV170-227), #428(OV170-214), #429(OV170-215), #431(OV170-212), #433(OV170-208), #436(OV170-222), #438(OV170-211), #441(OV170-213), #439(OV170-209 일부), #443(OV170-205), #446(OV170-216), #448(OV170-223), #449·#451(OV170-217 일부), #452(OV170-219), #454(OV170-220), #456(OV170-225), #458(OV170-207), #460(OV170-210), #462(OV170-221), #464·#466·#467·#471·#472·#474·#475·#476(OV170-224 일부), #468·#470(OV170-229). 남은 정식판 전 필수: 결함 5 나머지(질문 Q4)
- 2026-12-18부터 운영: PC가 꺼진 동안 cloud coordinator가 검토·병합·공유 문서 담당(실행 기록 [#390](https://github.com/gvm1229/aigent-hive/issues/390), [Decision inbox #394](https://github.com/gvm1229/aigent-hive/issues/394), [질문 #395](https://github.com/gvm1229/aigent-hive/issues/395)). 작업은 이슈 하나당 세션 하나: cloud는 `cloud-worker`, PC는 `local-task` 이슈
- [0.16.1 종료 상태](../archive/state/0.16.1-closeout.md) 보존

## 생성된 구현·수용 항목

- 항목별 상태: [활성 계획](PLAN.md)의 조각이 정본. 집계와 열린 항목은 `python scripts/check-plan-state.py --summary`로 출력
