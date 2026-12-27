# 인계: 0.17.0 마무리

> 작성: 2026-12-27, 시험판 37번 준비 작업
> 대상: 이 파일만 받고 시작하는 새 지휘 세션
> 기준: `develop` `c87ac60a4`(#780). Windows PC와 맥 설치판 `0.17.0-test.36`, 공개 안정판 `0.16.1`

이 파일과 저장소 지침(`AGENTS.md`, `.agents/directives/`)이 어긋나면 지침 우선, 어긋난 점은 유지관리자에게 보고. 진행률은 `python scripts/check-plan-state.py --summary`, 항목별 내용은 [활성 계획](PLAN.md)이 정본. 시험판 결과의 실행 번호는 [현재 상태](CURRENT.md).

## 1. 목표와 유지관리자 결정

**목표:** 0.17.0 정식판 출시 준비 완료. 정식판 tag, `main` 병합, 정식판 게시와 설치는 유지관리자의 명시 승인 필요.

| 결정 | 내용 |
| --- | --- |
| 번호 시험판 | 모든 검사가 통과하면 묻지 않고 빌드, 공개, 확인, PC 설치. 설치 전 백업 |
| 작업 방식 | 지휘 세션이 로컬 작업자 세션에 나눠 맡김. 클라우드 작업자는 유지관리자가 `orchestrator-cloud`를 부른 때만. 질문 없이 진행하고 진짜 질문은 끝에 한 번 |
| 보고 | 매 차례 끝에 진행률(%) 보고(#599). 모든 답은 한국어, 쉬운 말 |
| 작업자 모델(2026-12-24) | 작업자는 모델 표의 tier 2, 노력 `medium`. 지휘 세션은 tier 1. 사용량 때문에 낮은 tier만 가능하면 낮추지 않고 연기 |
| 속도 우선(2026-12-25) | PR은 빠른 검사만, 작업자는 바꾼 부분의 시험만. 전체 시험은 병합 뒤 `develop`에서 확인 |
| 사용량 | 측정값이 없다는 이유의 중단과 차단 금지. Claude 구독 로그인 토큰을 Anthropic 앱 밖에서 쓰는 모든 것 금지 |
| 갱신 우선 | 사용량 모니터가 잠시 멈추는 것보다 갱신이 실패 없이 끝나는 것이 우선(OV170-345) |
| 맥 검사 | GitHub 대신 유지관리자가 연 맥 세션에서 `scripts/mac-local-checks.py`로 실행([규칙](../../.agents/directives/references/local-ci.md)) |

## 2. 지금 상태

- 시험판 36번: 공개, 세 운영체제의 공개판 확인과 갱신 행렬 15작업 통과. Windows PC에 설치 완료
- 맥: 34번과 36번의 검사와 실제 갱신 통과, 36번 설치. 모니터 교체, 로그인과 잠자기 뒤의 동작은 미확인. 결과는 [기록](../research/overhaul/0.17.0-person-checks-results-2.md)
- 36번에 새로 든 변경: #765–#772. 세션 번호 확인 명령, 사용량 보류 문구, 복구 결과 표시, Antigravity 훅의 허락 창, npm 게시 순서와 대기, 한글 물음표 원인 기록(문서만)
- 36번 뒤 `develop`에 병합: #774–#778, #780. 자리 예약 거부 문구의 언어(OV170-380), 끊긴 부모 목록에서의 프로세스 번호 확인(OV170-381), 꺼진 설정을 알리는 미리 보기(OV170-382), 설정 요약의 바뀐 파일 수(OV170-383). #775, #776은 문서만
- 열린 제품 PR: 0개(2026-12-27 기준). 시작할 때 `gh pr list`로 다시 확인

## 3. 다음 할 일: 시험판 37번

1. 이 준비 PR 병합. 먼저 다른 제품 PR이 병합되면 `docs/test-release-intent.json`의 제품 지문 갱신
2. 병합한 `develop` 커밋의 전체 시험 통과 확인 뒤 `Release candidate` 실행. 공개가 끝날 때까지 제품 파일을 바꾸는 PR 병합 금지
3. 공개. 한도 20분을 넘으면 [복구 안내](../guides/npm-trusted-publisher.md)
4. 공개판 확인과 갱신 행렬(직전 시험판은 `0.17.0-test.36`), 백업 뒤 Windows PC 설치([절차](../../.agents/directives/references/development-workflow.md))
5. 37번을 설치한 PC에서 확인
   - 실제 Codex 앱에서 `hive session id`의 두 번호(OV170-381). 다시 실패하면 `data.programs_above`로 끊긴 위치 확인([기록](../research/overhaul/OV170-381.md))
   - 자리 예약 거부 문구의 언어(OV170-380), 보류 문구의 초기화 시각과 한국어(OV170-372), `hive project repair` 결과(OV170-375)
   - 35번에서 남은 확인: 하위 에이전트의 모델(OV170-369, OV170-370), 휴대폰의 Discord 메시지(OV170-373)
   - 나머지는 활성 계획에서 "시험판 34번"부터 "시험판 37번"까지 검색
6. 맥에서 확인
   - 설정이 꺼진 상태의 `hive usage monitor preview`(OV170-382)
   - `--summary`를 붙인 `hive setup` 안내의 바뀐 파일 수(OV170-383)
   - 36 → 37 갱신에서 모니터 교체, 14–17번, 21번([확인 목록](../guides/0.17.0-person-checks.md))
7. 그 밖의 사람 확인: 하루의 끝(18번), 1번 가운데 사용량 하한에서 멈춘 뒤 재개하는 경우

한글 물음표 조사(OV170-377)는 완료. 원인은 Hive가 아닌 Codex 작업자의 PowerShell 5.1 통로([기록](../research/overhaul/OV170-377.md)). [사람 확인 결과](../research/overhaul/0.17.0-person-checks-results.md)의 1번에 남은 "원인 미확인"은 지문이 고정된 그날의 기록이라 수정 없이 유지.

## 4. 37번 뒤에 남는 일

| 일 | 내용 |
| --- | --- |
| 실제 Supabase 재확인 | 새 프로젝트 만들기와 비밀번호 교체(OV170-276, OV170-358). 유지관리자 승인 필요 |
| 한국어 직접 설치의 갱신 | 공개된 34번 이후의 판으로 `hive update`와 `npx` 구제 확인(OV170-217, OV170-362) |
| 겹친 갱신 | 34번 이후의 판에서 다음 시험판으로 갈 때 증명 가능. 35번 설치에서는 겹친 갱신의 기록 없음(OV170-336, OV170-363) |
| macOS launchd의 한국어 거부 | 켤 수 없는 모니터의 한국어 이유. 실행 51924369194가 시작 전에 취소되어 미확인(OV170-359) |
| 사람이 할 확인 | [확인 목록](../guides/0.17.0-person-checks.md) |
| `hive-wiki` 시험의 macOS 실행 | `scripts/mac-local-checks.py`의 패키지 목록에 `hive-wiki` 없음(OV170-356의 새 시험 2개 포함) |
| 고정된 임시 파일 이름 | `write_marker`, `store.rs`, `sync.rs`에서 동시에 쓰면 늦은 쪽이 실패 가능. 미등록 |
| `--target`이 빠진 안내 명령 | `hive-render`의 `local_overrides.rs` 4곳, `project_upgrade/store.rs` 3곳. 미등록 |

그 밖의 미확인

- **앱을 연 상태의 복구**: 끊긴 Antigravity 설치의 복구는 앱을 닫은 상태에서만 확인(OV170-328)
- **정식판에서 시작한 실제 갱신**: 갱신 행렬은 모조 호스트 프로그램 사용(OV170-089)

0.17.1 후보는 [후속 목록](BACKLOG.md).

## 5. 유지관리자를 기다리는 일

| 할 일 | 필요한 것 |
| --- | --- |
| 맥의 14–17번과 21번 | 34번과 36번의 검사와 갱신은 완료. 유지관리자가 맥에서 직접 진행. 관련 이슈 [#565](https://github.com/gvm1229/aigent-hive/issues/565), [#629](https://github.com/gvm1229/aigent-hive/issues/629) |
| 실제 Supabase의 새 프로젝트 만들기 재확인(OV170-276, OV170-358) | OV170-358이 든 번호 시험판과 시험용 무료 프로젝트 1개의 생성·삭제 승인. 세 서비스의 나머지 확인은 [기록](../research/overhaul/OV170-276.md) 참고 |
| 옛 지식 잠금의 1시간 대기(OV170-378) | 유지 또는 단축의 결정 |
| Windows PC의 실제 확인 | `local-windows` 이슈의 실행 승인 |
| 정식판 0.17.0(OV170-011) | 정식 tag, `main` 병합, 게시, 설치의 명시 승인. 정식판 뒤의 일은 OV170-243, OV170-270, OV170-351뿐이며 정식판 조건에서 제외(2026-12-26, [계획](PLAN.md)) |

정식판 전 필수: 맥 검사와 `macos-hosted-checks.yml` 통과([규칙](../../.agents/directives/references/local-ci.md)), 마지막 시험판의 `stable-full` 갱신 행렬([OV170-089](../research/overhaul/OV170-089.md) 11.4).

2026-12-24 인계의 질문 10개는 `git show 89f44f4e4:docs/state/HANDOFF.md`의 5절에 보존. 6번(설정 이름)은 OV170-302로 해결. 나머지의 답은 이 문서에서 미확인이므로 다시 묻기 전에 계획과 결정 기록 확인.

## 6. 알아둘 함정

- 새 계획 번호를 쓰기 전에 열린 PR의 브랜치까지 검색. 이 문서 기준 다음 빈 번호는 `OV170-384`
- 출시 노트 `docs/releases/0.17.0.md`는 작업자의 직접 수정 금지. PR 본문의 `## 출시 노트`에 작성하고 지휘 세션이 추가. #774–#778, #780의 문구는 시험판 37번 준비 PR에서 추가
- 완료 표시는 선행 항목이 모두 완료여야 가능. OV170-340과 OV170-328은 확인을 마쳤지만 선행 항목 때문에 열린 상태
- 계획 조각은 32KiB 미만, `PLAN.md`와 `CURRENT.md`는 8KiB 미만. `0.17.0-cloud-sync.md`, `0.17.0-orchestrator-skill.md`, `0.17.0-usage-auto.md`, `0.17.0-autonomous-loop.md`는 새 항목 추가 전 정리 필요
- `docs/facts` 지문은 출시 준비 PR에서만 전체 갱신(OV170-297)
- 개발 빌드와 시험은 임시 사용자 폴더에서만 실행. 실제 사용자 폴더가 바뀐 사고 이력(OV170-323)
- `full-ci` 라벨은 앞 실행을 취소하지 않으므로 PR 최신 커밋의 `Protected merge gate` 실패는 실제 문제([OV170-347](../research/overhaul/OV170-347.md))
- 지침 파일을 고치면 `python scripts/check-agent-directives.py` 필수. `dev-check.py quick`에 포함
- GitHub의 애플 실리콘 맥은 배정까지 몇 시간씩 걸림. 애플 실리콘 작업의 일상 검사 재추가 금지. 전체 실행의 맥 작업은 인텔 맥만 사용(OV170-342)
- 저장소 기본 폴더는 여러 세션이 함께 사용. 작업은 새 작업 폴더에서 진행
- 커밋 메시지와 PR 본문에 AI 작성 표시 금지. 사용자 자료를 바꾸기 전 백업(맥 `~/hive-backups/`, Windows PC `F:\hive-backups\`)
