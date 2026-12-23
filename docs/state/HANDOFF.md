# 인계: 0.17.0 마무리

> 작성: 2026-12-23, 지휘 세션(이 Mac)
> 대상: 이 파일만 받고 시작하는 새 세션
> 기준: `develop` `c27446f81` 이후. 이 Mac 설치판 `0.17.0-test.26`, 공개 안정판 `0.16.1`

이 파일과 저장소 지침(`AGENTS.md`, `.agents/directives/`)이 어긋나면 지침 우선, 어긋난 점은 유지관리자에게 보고. 진행률은 [CURRENT](CURRENT.md)의 `HIVE:PLAN-STATE`, 항목별 내용은 [활성 계획](PLAN.md)이 정본.

## 1. 목표와 유지관리자 결정

**목표:** 0.17.0 정식판 출시 준비 완료. 정식판 tag·`main` 병합·정식판 게시는 유지관리자의 명시 승인 필요.

| 결정 | 내용 |
| --- | --- |
| 작업 방식 | 지휘 세션이 로컬 작업자 세션에 나눠 맡김. 클라우드 세션 시작 금지(`orchestrator-cloud`를 유지관리자가 부를 때만). 질문 없이 진행하고 진짜 질문은 끝에 한 번 |
| 보고 | 병합을 확인할 때마다 진행률(%) 보고. 모든 답은 한국어, 쉬운 말 |
| 작업자 수 | 평소 3명. overclock은 유지관리자가 새로 요청할 때만 켬(지금 꺼짐). 작업자 모델 `claude-opus-5-6`, 노력 `medium` |
| 문서 PR | 문서만 바꾸는 PR은 로컬 검사 통과 뒤 CI를 기다리지 않고 바로 병합(2026-12-23) |
| 구조 변경 | 0.17.0에 큰 변경 허용(2026-12-21). 사용자가 바뀐 모습을 한 번만 겪게 하려는 목적 |
| 로컬 작업 | `local-windows`와 `local-mac`으로 구분. 맥 검사는 GitHub 대신 유지관리자가 연 맥 세션에서 `scripts/mac-local-checks.py`로 실행([규칙](../../.agents/directives/references/local-ci.md)) |
| 사용량 D4 | Claude 구독 로그인 토큰을 Anthropic 앱 밖에서 쓰는 모든 것 금지 |
| 사용량 D6(2026-12-23) | 사용량을 잴 수 없는 환경에서도 자동 작업자 시작 통과, 한 번 알림. 구현 전(OV170-246) |
| 사용량 D7(2026-12-23) | `hard-cap`에서 선을 넘으면 초기화까지 직접 시킨 일도 정지, 새 측정값이 선 안쪽이면 해제. 구현됨(#556) |

## 2. 지난 세션에서 끝난 것

- 병합: #552(작업 종료 때 자동 인계, OV170-239), #553(겹치는 Skill 폐기, OV170-238), #554·#555(사용량 자동 측정과 결함 수정, OV170-245), #556(사용량 원천 정비, OV170-240), #557(로컬 CI 규칙)
- 시험판 26번 설치와 사용량 자동 측정 확인(이 Mac의 데스크톱 앱). 26번에는 #552·#553·#555·#556이 **없음**
- 모델 표: 새 서명 키, 첫 게시 `2.0.3`, GitHub Environment 지문 갱신

## 3. 시작 순서

1. 최신 `develop`을 받고 CI 확인. 확인된 상태: `6fa9be870`(#555까지) 전체 통과. `11c1bc262`(#556)는 GitHub 검사 취소, 이 Mac에서 관련 시험만 통과. `c27446f81`(#557)은 실패: 지침 크기 검사(이 인계와 같은 PR에서 수정)와 macOS 실행기 부족 취소. 새 `develop` 실행의 Windows·Linux 결과 확인 필수
2. 지휘권 넘겨받기: 원래 저장소 폴더에서 `hive session slot status`로 세대 번호를 본 뒤 `takeover`. 이전 지휘 세션이 끝난 것을 세션 목록에서 확인했을 때만 `--previous-owner-ended`
3. 작업자 자리 비우기: 3자리 모두 점유(OV170-240·238·239). PR은 모두 병합됐고 작업 폴더 4개(OV170-237 포함)에 커밋 안 된 파일 없음. 세션 보고를 읽고, 폴더의 Git 제외 파일을 살펴본 뒤 세션 보관 → 작업 폴더 삭제 → 브랜치 삭제 → `release`. 실제 앱 확인(4.2)은 새 세션으로도 가능
4. 다음 작업자 시작. 원격 조종(Remote Control) 중에는 유지관리자 메시지로 시작한 차례에서만 새 세션 시작 가능

## 4. 할 일(순서대로)

### 4.1 작업자에게 나눌 구현

서로 다른 부분이라 동시에 진행 가능. 범위와 완료 기준은 각 계획 항목.

| 항목 | 일 | 계획 |
| --- | --- | --- |
| OV170-246 | 잴 수 없는 환경의 자동 작업자 통과(D6) | [사용량 auto](../plans/active/0.17.0-usage-auto.md) |
| OV170-232 | macOS·Linux 사용량 감시기. 구현 가능, 완료 표시는 OV170-230 뒤 | [시험판 수정 2](../plans/active/0.17.0-prerelease-fixes-2.md) |
| OV170-231 | 다른 컴퓨터에서 폐기한 지식의 가져오기 충돌 | [시험판 수정 2](../plans/active/0.17.0-prerelease-fixes-2.md) |

### 4.2 시험판 27번과 실제 확인

위 구현 뒤 시험판 27번 공개 → 백업 → 이 Mac 설치. 순서와 명령은 [출시 자격](../../.agents/directives/references/release-qualification.md). npm에 새 꾸러미가 늦게 보이면 `test` 꼬리표를 확인한 뒤 `recover_published_packages=true`로 다시 실행하고, 게시가 끝날 때까지 `develop` 병합 보류.

설치 뒤 확인:

- Claude·Codex에서 작업 종료 때 자동 인계와 새 세션의 이어받기(OV170-239)
- 터미널과 데스크톱 앱의 사용량 동작, `disableAllHooks` 환경(OV170-240·246)
- overclock 중 네 번째 작업자(유지관리자가 overclock을 요청한 때만)
- 같은 지식 묶음을 다시 가져올 때 충돌 0개(OV170-231), 감시기 켜기·자동 시작·끄기(OV170-232)

### 4.3 기한 있는 일: Windows PC(OV170-230, 2026-12-27 15:00 KST)

- [#484](https://github.com/gvm1229/aigent-hive/issues/484). 기록은 시험판 24번 설치까지. 24시간 끊김 없는 측정의 결과 기록 없음 → Windows PC에서 확인
- 같은 PC의 임시 설정 되돌리기: Claude 사용량 보호를 `hard-cap`으로 바꿔 둔 상태. OV170-234 수정이 든 판(25번 이상)을 설치하고 하위 에이전트 시작을 확인한 뒤 아래 실행

```bash
hive usage-guard set --mode auto --tool claude
```

- overclock의 macOS·Windows 차이: [조사 의뢰](../research/overhaul/OV170-244-windows-comparison.md)를 유지관리자가 Windows 세션에 전달. 기한 없음, macOS 세션의 재조사 불필요

### 4.4 다른 세션이 연 PR

셋 모두 `develop`과 충돌 상태. 내용을 확인하고 충돌을 푼 뒤 병합 또는 닫기.

- [#539](https://github.com/gvm1229/aigent-hive/pull/539): 시험판마다 Claude 플러그인을 새로 복사(OV170-241). 새 시험판의 플러그인 변경이 Claude에 닿는지와 직결되므로 시험판 27번 전에 처리. CI의 `Transfer producer (macos-latest)`와 병합 관문도 실패 표시
- [#545](https://github.com/gvm1229/aigent-hive/pull/545): 끝난 계획 조각 보관. `PLAN.md`가 8,192바이트 한도에 거의 닿아 새 항목 등록에 필요
- [#530](https://github.com/gvm1229/aigent-hive/pull/530)(초안): OV170-209·224 완료 기록

### 4.5 나머지와 정식판 준비

- OV170-201: 새 신뢰 파일 3개가 `develop`에 있음. 계획의 확인 단계를 실행해 완료 처리
- 남은 `agent-owned`·`awaiting-external-evidence` 항목은 [CURRENT](CURRENT.md) 목록대로. Windows PC 확인은 `local-windows` 이슈에 정리
- [업데이트 경로 감사](../plans/active/0.17.0-update-path-audit.md)의 정식판 전 필수 결함
- `release-publish.yml`의 npm 대기 6분이 짧았던 문제
- `main` 병합 뒤: 모델 표 동기화 workflow 1회 실행과 `hive roster models --refresh` 확인(OV170-243), 실행기 부족 자동 재시도(`ci-runner-retry.yml`) 작동 확인

## 5. 유지관리자에게 할 질문(답을 기다리지 않고 진행)

1. Windows PC 감시기의 완료 기준에 Codex 데스크톱 작업을 실제로 멈추는 연결(`--desktop-stop on`)을 넣을지, 알림만으로 충분한지(#484)
2. overclock을 켤지. 이전 추천은 시험판 27번 설치 뒤
3. Codex에도 요청마다 응답 언어를 알리는 훅을 넣을지
4. [재작성 계획](../plans/active/solid-rewrite.md) 전체를 0.17.0 정식판 앞으로 옮길지. 결정 전 시작 금지

## 6. 알아둘 함정

- 지침 파일을 고치면 `python3 scripts/check-agent-directives.py` 필수. 문서만 바꾼 PR의 CI는 이 검사를 건너뛰어 병합 뒤 `develop`에서야 실패(#557에서 발생). 이제 `dev-check.py quick`에 포함
- 지침의 사실 문서 지문은 `python3 scripts/repin-fact-sources.py`, 계획 상태는 `python3 scripts/check-plan-state.py --write`로 갱신
- `hive-cli`는 실행 파일 전용이라 시험은 `cargo test -p hive-cli --bins`. 이 Mac에서는 Claude Code 샌드박스 밖에서 실행
- 이 Mac에만 있는 시험 문제: `test_static_contracts`는 PIL 필요, `test_korean_language_core`는 `HIVE_BIN` 필요, `test_agents_symlink_is_rejected_before_external_fifo_read`는 컴퓨터가 바쁘면 시간 초과, `test_comparison_argument_contract_keeps_readonly_help_and_exact_user_scope`는 macOS에서 실패
- 시험판 26번에서는 이 결함으로 전달한 사용량이 무시될 가능성: 오래된 직접 측정값이 있는 세션. 수정은 #555
- `~/.agents/skills/`에 남은 `team-execution`·`multi-goal` 사본은 0.17.0 시험판이 쓴 것으로, 갱신해도 자동 정리되지 않음(#553의 알려진 한계)
- 커밋 메시지·PR 본문에 AI 작성 표시 금지. 사용자 자료를 바꾸기 전 백업(이 Mac `~/hive-backups/`, Windows PC `F:\hive-backups\`)
