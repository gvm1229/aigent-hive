# 현재 상태

- 제품 버전: `0.17.0`
- 공개 안정판: `0.16.1`(2026-11-26 출시). 최신 번호 시험판: `0.17.0-test.31`(2026-12-26 공개). 설치판: Windows PC는 `0.17.0-test.31`, 맥은 `0.17.0-test.29`. 다음 시험판: `0.17.0-test.32`
- 시험판 31번 판정(2026-12-26): 공개와 자동 확인 통과, Windows PC 설치 완료, 맥 확인 대기
  - 빌드와 공개: `develop` 81b8abdcd에서 빌드 실행 51805090913, 공개 실행 51811331710 성공. npm 패키지 여섯 개의 `test` tag는 `0.17.0-test.31`, `latest`는 `0.16.1`. GitHub 출시 `v0.17.0-test.31` 확인
  - 공개판 확인: 실행 51812734503에서 Windows x64, Linux musl x64, macOS arm64 통과
  - 갱신 행렬: 실행 51812780314의 15작업 모두 통과(0.10.1, 0.11.0, 0.13.1, 0.16.1, 시험판 29번을 Linux, macOS, Windows에서 갱신). 30번을 막은 Windows `host-lock` 실패(OV170-340)의 해결 확인
  - Windows PC: 29번에서 31번으로 갱신. 첫 `hive update`는 종료 5로 실패, 재시도 성공. 세 호스트 모두 31번. 끊겨 있던 Antigravity 설치는 수동 조치 없이 복구(앱을 닫은 상태, 연 상태는 미확인). 전역 지침은 Hive 구역 밖 변경 0건. 백업 `F:\hive-backups\2026-12-26-0136-before-test31`
  - 맥: 미실행. 요청문은 준비 완료, 유지관리자의 실행 대기. macOS `cargo clippy`, 클라우드 시험, 설치 잠금(OV170-336)은 실제 맥에서 미확인
- 시험판 31번 설치와 그 뒤에 발견한 결함. 모두 `develop`에서 수정, 시험판 32번으로 확인 예정
  - OV170-345(PR #713): 사용량 모니터와 겹친 갱신의 실패 두 가지. `monitor changed after setup`과 `monitor operation already running`. 뒤의 것이 위 종료 5의 원인
  - OV170-346(PR #715): 정상인 실제 프로젝트 5개를 "갱신이 중간에 멈춤"으로 알림. 시험판 30번(PR #655, #657)에서 추가한 판정의 결함
  - `hive setup --join <service>`(PR #714): 실제 실행 파일에서 `Unknown project setup option`으로 실패
- 31번 뒤 병합한 기능: 여러 컴퓨터의 설정 맞추기 OV170-283(PR #711), 업그레이드 뒤 클라우드 질문 OV170-284(PR #712), 여러 컴퓨터 안내서 OV170-282(PR #714). 실제 계정 확인은 OV170-276
- 시험판 30번(2026-12-25 공개): 갱신 행렬의 Windows 실패(실행 51764735736) 때문에 PC와 맥에 설치하지 않고 31번으로 대체. 맥 검사에서 나온 `cargo clippy` 실패(PR #703)와 `hive.cloud-busy` 20회 중 20회 실패(PR #696)는 수정, 맥에서 재확인 전
- 작업: 단계 7 0.17.0. [활성 계획](PLAN.md), 2026-12-11부터 작업마다 `develop`에서 만든 작업 브랜치([개발 작업 방식](../../.agents/directives/references/development-workflow.md))
- **최우선**(유지관리자 2026-12-20, Decision inbox [#394](https://github.com/gvm1229/aigent-hive/issues/394)): 사용량 감시기 멈춤 수정 OV170-230([#484](https://github.com/gvm1229/aigent-hive/issues/484), PR #486). 0.17.0의 다른 모든 일보다 먼저. 완료 기준은 PR 병합이 아닌 수정이 든 번호 시험판 공개, 유지관리자 PC 설치(백업 먼저), 새 판의 측정 확인까지. 24시간 측정은 유지관리자 결정(2026-12-24)으로 약 21.5시간에서 종료하고 통과 처리(끊김 2회 확인 뒤 스스로 회복), 남은 것은 29번 설치 뒤 `monitoring_verified: true` 확인. 기한 2026-12-27 15:00 KST(06:00Z), 그 주간 초기화를 실제 보호 시험(OV170-053)에 사용. cloud coordinator는 #486 병합 뒤 번호 시험판 공개를 막는 것이 없게 유지. 백그라운드 감시기의 Claude·Antigravity 측정은 원본 부재와 자격 증명 사용 금지로 불가(이유는 #484)
- 현재 요청(2026-11-28 유지관리자): 0.17.0 승인, cloud에서 `autonomous-workflow` 기준으로 진행. 중간 질문 없이 끝까지, 질문은 마지막에 한 번. 정식 출시는 준비만
- 현재 위치: `python scripts/check-plan-state.py --summary` 기준. 완료 근거: [OV170-001](../research/overhaul/OV170-001.md)·[자율 루프](../research/overhaul/OV170-loop.md)·[OV170-012](../research/overhaul/OV170-012.md)·[OV170-025](../research/overhaul/OV170-025.md)·[OV170-015](../research/overhaul/OV170-015.md)·[OV170-016](../research/overhaul/OV170-016.md)·[OV170-017](../research/overhaul/OV170-017.md)·[OV170-018](../research/overhaul/OV170-018.md)·[OV170-019](../research/overhaul/OV170-019.md)·[OV170-023](../research/overhaul/OV170-023.md). [0.17.0 인계](../research/overhaul/OV170-handoff-2026-12-14.md)
- **다음 시작점**(2026-12-26): [인계 파일](HANDOFF.md). 시험판 32번의 빌드, 공개, 확인, Windows PC 설치. 지휘 계획의 배경: [지휘 계획](../research/overhaul/OV170-orchestration-2026-12-21.md)
- 이전 시작점(2026-12-15): [0.17.0 인계](../research/overhaul/OV170-handoff-2026-12-14.md). 열린 PR 검토, OV170-077 계획, OV170-103 갱신 실패 안내([근거](../research/overhaul/OV170-103.md)), `0.17.0-test.19`, 대표 칸 갱신 행렬(0.10.1·0.11.0·0.13.1·0.16.1 × 3 OS, 2026-12-15 결정), 이 PC 확인, OV170-008 실제 실행, 정식판 질문 순서. PR #262는 0.17.0 유지([OV170-104](../research/overhaul/OV170-104.md))
- 2026-12-09 병합: PR #233(setup·갱신이 항상 새 프로젝트 구조), #234(Hades 자동 정리·팀 작업 레인 폴더 정리), #235(Apollon 저장 위치별 알림, `remember --scope`·프로젝트 collection 저장·기록 안 함 알림, 제품 규칙 지침 이전). [프로젝트 맞추기](../plans/active/0.17.0-project-sync.md)·[하위 기능 호출 안내](../archive/plans/0.17.0-subfunction-notices.md)에 기록
- 2026-12-18 병합: #393(번호 시험판 Windows 후보 확인을 GitHub Actions로), #388(OV170-204 npm 갱신 뒤 활성 확인), #392(OV170-188 디스크 여유 공간 10% 기준), #378(cloud 우선·`local-task` 이슈), #398(cloud 작성 표시 끄기), #386(번호 시험판 PC 설치 지침), #405(보관 전 세션 보고 읽기), #402(모든 AI 제공자 작성 표시 금지), #400(main 일회성 예외 기록), #399(OV170-180 세션 문맥 원천, PC 확인 대기 [#401](https://github.com/gvm1229/aigent-hive/issues/401)), #391(OV170-022 세션이 연 탭 다시 쓰기), #396(coordinator 규칙), #410(감사 결함 13–24 재현 시험), #415(업데이트 경로 감사 결함 OV170-205–228, 결함 1–9 정식판 전 필수), #413(OV170-158 제품 orchestrator Skill, PC 확인 [#414](https://github.com/gvm1229/aigent-hive/issues/414)), #406(모든 AI 제공자 작성 표시 차단·`chore/` 금지, PR 본문은 끝의 cloud 환경 꼬리말 한 덩어리만 예외)
- 2026-12-18 감사 결함 수정 병합([업데이트 경로 감사 계획](../plans/active/0.17.0-update-path-audit.md)): #419(OV170-206), #422(OV170-218), #423(OV170-228), #425(OV170-226), #426(OV170-227), #428(OV170-214), #429(OV170-215), #431(OV170-212), #433(OV170-208), #436(OV170-222), #438(OV170-211), #441(OV170-213), #439(OV170-209 일부), #443(OV170-205), #446(OV170-216), #448(OV170-223), #449·#451(OV170-217 일부), #452(OV170-219), #454(OV170-220), #456(OV170-225), #458(OV170-207), #460(OV170-210), #462(OV170-221), #464·#466·#467·#471·#472·#474·#475·#476(OV170-224 일부), #468·#470(OV170-229). 남은 정식판 전 필수: 결함 5 나머지(질문 Q4)
- 2026-12-18부터 운영: PC가 꺼진 동안 cloud coordinator가 검토·병합·공유 문서 담당(실행 기록 [#390](https://github.com/gvm1229/aigent-hive/issues/390), [Decision inbox #394](https://github.com/gvm1229/aigent-hive/issues/394), [질문 #395](https://github.com/gvm1229/aigent-hive/issues/395)). 작업은 이슈 하나당 세션 하나: cloud는 `cloud-worker`, PC는 `local-task` 이슈
- [0.16.1 종료 상태](../archive/state/0.16.1-closeout.md) 보존

## 생성된 구현·수용 항목

- 항목별 상태: [활성 계획](PLAN.md)의 조각이 정본. 집계와 열린 항목은 `python scripts/check-plan-state.py --summary`로 출력
