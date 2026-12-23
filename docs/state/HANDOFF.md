# 인계: 0.17.0 마무리

> 작성: 2026-12-24 새벽, Windows PC 지휘 세션
> 대상: 이 파일만 받고 시작하는 새 세션
> 기준: `develop` `0009dab8a`(#583)과 시험판 28번. Windows PC 설치판 `0.17.0-test.28`, 맥 설치판 `0.17.0-test.26`, 공개 안정판 `0.16.1`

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
| 사용량 모니터(2026-12-23) | 세션과 직접 시킨 일의 중단 기능 전부 제거, 이름을 "사용량 모니터"로 변경. 자동 작업의 새 시작 제한과 작업 추천은 유지. 시험판 29번([ADR-0032](../decisions/ADR-0032-usage-monitor-only.md), [계획](../plans/active/0.17.0-usage-monitor.md)) |

## 2. 지난 세션에서 끝난 것

- 시험판 28번 공개와 Windows PC 설치(#571, 백업 `F:\hive-backups\2026-12-23-0.17.0-test.28`). 꺼져 있던 감시기가 저절로 시작. OV170-249·250·252 완료([기록](../research/overhaul/OV170-251.md))
- 병합 순서를 한 세션이 조율: #572·#571·#578·#580·#579·#581 병합. 이어서 #570(`wrap-up` Skill)과 #575(프로젝트 기능 전부 켜기) 병합. 이 파일을 담은 #582가 마지막
- 28번 검토: 측정 실패의 작업 중단 0회와 오류 Discord 알림 0건, 새 알림 문구를 #571 코드에서 확인. 실제 Discord 모양은 미확인(4.2)
- 시험판 27번 공개와 Windows PC 설치(백업 `F:\hive-backups\2026-12-23-0.17.0-test.27`). Claude 플러그인이 새 사본으로 바뀐 것 확인
- 병합: #539·#559·#545·#561·#530, 후속 목록 정비 #563, 맥 검사의 맥 로컬 이전 #564
- 결정: 상태 문서 네 개를 `docs/state/`에 모음. 로컬 작업은 `local-windows`·`local-mac` 이슈로 구분. 맥에서 자동 시작 없음. 배포용 애플 실리콘 파일은 GitHub의 인텔 맥에서 제작(#568)
- 2026-12-24 새벽: #570·#575·#582·#583 병합 확인. `develop` `1597c5ab5`(#582)까지 전체 CI 통과, `0009dab8a`(#583)는 미확인. OV170-254를 작업자에게 맡겨 PR #584 열림
- 세션 이름 확인(Windows, Claude 데스크톱 앱): `UserPromptSubmit` 훅의 `sessionTitle`은 Claude Code 기록에는 적히나 앱이 자기 이름으로 덮어씀. 앱의 세션 이름 변경 도구는 작동. 사용자가 직접 연 세션은 미확인. 유지관리자 결정: 데스크톱 앱은 앱 도구, CLI는 훅(OV170-263)
- 유지관리자 결정(2026-12-24): 작업자는 모델 표의 tier 2만 사용, 지휘 세션은 tier 1. 사용량 때문에 낮은 tier만 가능하면 낮춰 돌리지 않고 미룸

## 3. 시작 순서

1. 최신 `develop`을 받고 PR #584(OV170-254)의 CI와 작업자 최종 보고 확인. 작업 폴더 `.claude/worktrees/busy-archimedes-ba90aa`, 브랜치 `feature/usage-monitor-remove-stops`
2. #584 검토: 지시 범위 밖 변경 여부(계획 문서는 기록 연결 한 줄만 허용), UM-1–UM-4 근거, 이 PC 전체 묶음에서 시간 초과한 `test_setup_console_interrupt`가 CI의 Windows 검사에서 통과하는지. 통과하면 병합하고 진행률 보고
3. 자리 기록 넘겨받기: 저장소 폴더에서 `hive session slot status` 뒤 `takeover --previous-owner-ended`(앞 지휘 세션이 끝난 것을 세션 목록에서 확인한 뒤). 1세대 자리 1번이 OV170-254(`pr-open`)를 잡고 있음. 병합·작업 폴더 삭제·브랜치 삭제·작업자 세션 보관 뒤 `release`
4. 병합 뒤 문서 작업자 하나로 `CURRENT.md`·`PLAN.md` 갱신, 이어서 OV170-257·255·256을 나눠 진행하고 257 뒤 258
5. 4.1의 24시간 측정 결과 확인

## 4. 할 일(순서대로)

### 4.1 24시간 측정 (기한 있음)

- Windows PC에서 2026-12-23 22:33 KST 시작. 2026-12-24 22:33 KST 이후 `hive usage monitor status`로 끊김 확인 뒤 [#484](https://github.com/gvm1229/aigent-hive/issues/484)에 기록하고 OV170-230 완료 처리. 전체 기한 2026-12-27 15:00 KST
- 측정 중에는 PC와 Codex 앱을 켜 두고, 이 PC에 새 시험판 설치 금지. 끊기면 늦어도 **2026-12-26 15:00 KST** 전에 다시 시작

### 4.2 함께 확인할 것

- OV170-251의 남은 확인: 28번 설치 뒤 새로 연 Claude Code 세션의 값, 실제 Discord 채널에서 세 도구 알림의 모양
- 임시 설정 되돌리기: 하위 에이전트 시작을 확인한 뒤 실행

```bash
hive usage-guard set --mode auto --tool claude
```

- Codex CLI 0.179.0의 `codex plugin list --json`이 60초 안에 답하지 않아 Codex가 `unverified`. 답이 돌아오면 `hive update`를 한 번 더 실행

### 4.3 다음 구현

| 항목 | 일 |
| --- | --- |
| OV170-254 → 257 → 258 → 255 → 256 | 사용량 모니터 전환([계획](../plans/active/0.17.0-usage-monitor.md)). 시험판 29번, 가장 먼저 진행. 254는 PR #584 검토 대기 |
| OV170-263 | Claude Code 세션 이름에 `[orchestrator]` 표시. 계획과 설계는 `feature/orchestrator-progress-report` 브랜치의 PR이 `develop`에 들어온 뒤 시작. 사용량 코드와 겹치지 않아 254 뒤 항목과 함께 진행 가능 |
| OV170-246 | 잴 수 없는 환경의 자동 작업자 통과(D6) |
| OV170-247 | 자리 예약 없이 시작한 작업자까지 세고 제한 |
| OV170-248 | 호스트 프로그램 버전 안내와 자동 갱신 제안 |
| OV170-260 | Codex 목록 명령이 멈춰 28번 갱신이 Codex를 건너뛴 문제 |
| OV170-231 | 다른 컴퓨터에서 폐기한 지식의 가져오기 충돌 |
| OV170-232 | macOS·Linux 사용량 감시기. 완료 표시는 OV170-230 뒤 |

### 4.4 맥에서 할 일

유지관리자가 맥에서 세션을 연 때만 실행. [#565](https://github.com/gvm1229/aigent-hive/issues/565)와 다른 `local-mac` 이슈. 28번 후보(run 51335115236)의 `--candidate-run` 확인 요청은 #565에 등록 완료.

### 4.5 나머지와 정식판 준비

- OV170-201: 새 신뢰 파일 3개가 `develop`에 있음. 계획의 확인 단계를 실행해 완료 처리
- 남은 항목은 [CURRENT](CURRENT.md) 목록대로. Windows PC 확인은 `local-windows` 이슈에 정리
- [업데이트 경로 감사](../plans/active/0.17.0-update-path-audit.md)의 정식판 전 필수 결함
- `release-publish.yml`의 npm 대기 6분이 짧았던 문제
- 정식판 전: 맥 검사 두 가지와 `macos-hosted-checks.yml` 통과([규칙](../../.agents/directives/references/local-ci.md))
- `main` 병합 뒤: 모델 표 동기화 workflow 1회 실행과 `hive roster models --refresh` 확인(OV170-243), 실행기 부족 자동 재시도(`ci-runner-retry.yml`) 작동 확인

## 5. 유지관리자에게 할 질문(답을 기다리지 않고 진행)

1. overclock을 켤지
2. Codex에도 요청마다 응답 언어를 알리는 훅을 넣을지
3. [재작성 계획](../plans/active/solid-rewrite.md) 전체를 0.17.0 정식판 앞으로 옮길지. 결정 전 시작 금지

## 6. 알아둘 함정

- 여러 세션이 같은 번호를 골라 두 번 충돌. 새 번호를 쓰기 전에 열린 PR의 브랜치까지 검색. 다음 빈 번호는 계획 `OV170-264`(261–263·270은 사용 중), 출시 노트 `SCOPE-73`(71은 OV170-262, 72는 #584)·`COMPAT-19`
- 시험판 공개가 끝날 때까지 제품 파일을 바꾸는 PR 병합 금지. 시험 의도에 기록한 제품 지문이 달라져 공개 검사에서 거부
- `CURRENT.md`·`PLAN.md`를 고치는 PR은 하나씩 병합. 집계가 매번 충돌하며 합친 뒤 다시 생성
- 저장소 기본 폴더는 병합이 끝난 `feature/natural-korean-upstream`에 있음. 여러 세션이 함께 쓰므로 작업은 새 작업 폴더에서 진행. `.claude/worktrees/persistent-mode-plan`에는 커밋하지 않은 옛 계획 초안 3개가 있어 삭제 전 확인 필요
- 지침 파일을 고치면 `python3 scripts/check-agent-directives.py` 필수. 문서만 바꾼 PR의 CI는 이 검사를 건너뛰어 병합 뒤 `develop`에서야 실패(#557에서 발생). 이제 `dev-check.py quick`에 포함
- 지침의 사실 문서 지문은 `python3 scripts/repin-fact-sources.py`, 계획 상태는 `python3 scripts/check-plan-state.py --write`로 갱신
- `hive-cli`는 실행 파일 전용이라 시험은 `cargo test -p hive-cli --bins`. 이 Mac에서는 Claude Code 샌드박스 밖에서 실행
- 이 Mac에만 있는 시험 문제: `test_static_contracts`는 PIL 필요, `test_korean_language_core`는 `HIVE_BIN` 필요, `test_agents_symlink_is_rejected_before_external_fifo_read`는 컴퓨터가 바쁘면 시간 초과, `test_comparison_argument_contract_keeps_readonly_help_and_exact_user_scope`는 macOS에서 실패
- 고친 지침이나 `.github` 설정을 읽는 시험이 여러 묶음에 흩어져 있음. PR 전에 문서·출시 묶음 전체와 `test_hive_skills`·`test_static_contracts` 실행(#564에서 두 번 실패)
- GitHub의 애플 실리콘 맥은 배정까지 몇 시간씩 걸림. 일상 검사에 맥 작업 재추가 금지
- 시험판 26번에서는 이 결함으로 전달한 사용량이 무시될 가능성: 오래된 직접 측정값이 있는 세션. 수정은 #555
- `~/.agents/skills/`에 남은 `team-execution`·`multi-goal` 사본은 0.17.0 시험판이 쓴 것으로, 갱신해도 자동 정리되지 않음(#553의 알려진 한계)
- 커밋 메시지·PR 본문에 AI 작성 표시 금지. 사용자 자료를 바꾸기 전 백업(이 Mac `~/hive-backups/`, Windows PC `F:\hive-backups\`)
