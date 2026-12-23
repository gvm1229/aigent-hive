# CI 빠른 사전 검사와 신뢰 기록

> 기준일: 2026-12-18
> 구분: CI 기반 작업(0.17.0 완료 기준 밖, `PLAN.md` Active fragments 미등록)
> 작업 브랜치: `feature/ci-fast-prepush-check`(`origin/develop`에서 생성)
> 장소: cloud 세션. 유지관리자 Windows PC가 필요한 단계는 `local-task` 이슈로 분리

## 배경

- CI 전체 약 40분, `Rust (Linux full)` 39분이 결정 경로
- merge train 2: CI 4회, 실제 실패 3건 중 2건(Skill 지문 불일치, 한국어 문서 서술형 어미)은 1분 안의 로컬 검사로 발견 가능
- 같은 묶음의 다른 작업: `.github/workflows/ci.yml`(B 세션), `.github/workflows/update-matrix.yml`(C 세션). 이 작업의 변경 범위는 `scripts/`, 해당 시험, `docs/`, `AGENTS.md` 한 줄

## 요구와 완료 조건

1. `python scripts/dev-check.py quick`: Linux cloud 컨테이너와 Windows에서 1–3분, 첫 실패에서 중단
2. `check-human-documentation-style.py --changed`: `origin/develop` 분기점 대비 바뀐 파일만 검사. `--all` 출력·종료 코드 유지
3. 시험 실행 기록의 `flaky` 표시: 실패 뒤 다시 실행해 통과한 시험을 조용한 통과 대신 기록. 통과·실패 판정 불변
4. `docs/research/ci/escaped-bugs.md`: CI 통과 뒤 사용자·실제 PC 확인에서 나온 결함 표
5. 개발 안내서와 `AGENTS.md`에 push 전 `quick` 실행 안내. git 훅 자동 설치 제외

제외: CI 작업 흐름 파일, 제품 코드(`crates/`), 0.17.0 완료 기준·`PLAN.md`·`CURRENT.md` 변경, 시험판·출시

## 결정

- 계획 위치: 등록하지 않은 이 문서. `check-plan-state.py`는 Active fragments 등록 조각만 집계하므로 0.17.0 기준 수 170 유지
- `quick` 실행: 외부 패키지 없는 표준 Python(`sys.executable`)과 `cargo`만 사용. `uv` 격리 환경과 `Run` 실행 기록 생략(프로세스 목록 수집·Windows `pwsh` 호출 비용 제거). push 전 확인용이며 근거 기록 아님
- 지문 기준: Skill 지문과 `docs/facts` 고정 지문은 HEAD 커밋 blob 기준(push 대상과 같은 바이트, Windows CRLF checkout 영향 없음). 나머지 검사는 작업 트리 기준. 커밋 안 된 변경이 있으면 경고 한 줄
- 문체 검사 변경 파일: `git merge-base <base> HEAD` 대비 작업 트리 차이(커밋·미커밋, 삭제 제외)와 추적 안 된 새 파일. `--all`과 같은 후보 규칙. 예외 목록 파일이 바뀌면 목록의 모든 경로도 검사. 오래된 예외 판정은 검사한 경로의 항목만
- 기준 ref: 기본 `origin/develop`. 없으면 명확한 오류(자동 추측 없음)
- `flaky` 판정: 현재 래퍼에는 자동 재실행 없음. 같은 컴퓨터의 이전 실행 기록(`tests/work/runs`, `tests/results/runs`) 중 같은 시작 소스 지문(커밋·추적 변경·추적 안 된 소스 지문)과 같은 명령으로 실패한 기록이 있으면 이번 통과를 `flaky`로 기록. lane 실행은 lane 이름 단위로도 비교(`--all` 실패 뒤 `--lane` 통과 포함). 판정 오류는 `flaky_check_error`로만 기록하고 결과 불변
- CI 재실행: GitHub Actions의 `GITHUB_RUN_ATTEMPT`가 2 이상이면 `ci_run_attempt` 기록. 새 runner에는 이전 기록이 없어 `flaky` 자동 판정 불가(한계로 명시)
- 기각: 실패 시험 자동 재실행 도입(판정 의미 변경), 문체 검사 병렬화(Linux 3.4초, Windows 지연 원인 미확인)

## 단계

### S1 문체 검사 변경 파일 방식

- 변경: `scripts/check-human-documentation-style.py`
  1. `inventory()`의 제외 규칙을 `included(relative)`로 분리, `--all`은 기존 순서·결과 그대로
  2. `changed_candidates(root, base)`: merge-base, `git diff --name-only -z --diff-filter=d <merge-base>`, `git ls-files --others --exclude-standard -z`, 후보·제외 규칙 적용
  3. `scan(root, allowlist, candidates=None)`: 후보 목록을 받으면 그 파일만 검사, 오래된 예외 판정은 검사 경로 한정
  4. 선택지: `--all`과 `--changed` 중 하나 필수, `--base`(기본 `origin/develop`)는 `--changed` 전용, `--expect-inventory-*`는 `--all` 전용. `--changed` 출력에 `mode`·`base`·`merge_base` 추가
  5. git 실패(ref 없음 등): JSON `status: invalid`와 종료 2
- 확인: `tests/conformance/documentation/test_human_documentation_style.py`에 임시 git 저장소 시험(바뀐 파일만 검사, 바뀌지 않은 위반 파일 무시, 미추적 새 파일 포함, 삭제 파일 무시, 예외 목록 변경 시 전체 예외 경로 검사, 없는 기준 ref 거부, `--all` 출력 형태 유지)

### S2 `dev-check.py quick`

- 변경: `scripts/dev-check.py`
  - `quick` 방식 추가, 추가 인자는 `--base <ref>`만 허용
  - 순서: `cargo fmt --all --check` → `check-plan-state.py` → `check-markdown-links.py` → `check-state-registry.py` → Skill 지문 → `docs/facts` 고정 지문 → 바뀐 파일 문체 검사
  - Skill 지문: HEAD의 `harness/template/.hive/config/active-skills.yml.jinja`에서 `name`·`content_digest` 쌍 추출, HEAD의 `harness/skills/<name>/SKILL.md` SHA-256과 비교(`tests/validate_scaffold.py`와 같은 규칙)
  - 고정 지문: HEAD의 `docs/facts/{en,ko}/*.md` 앞머리 `repo:<경로>#sha256:<값>`을 HEAD blob의 `repository_digest`와 비교
  - 단계마다 이름·소요 시간 출력, 첫 실패에서 단계 이름과 함께 종료 2, 끝에 전체 시간
- 확인: `tests/conformance/documentation/test_dev_check.py`에 순서·중단·인자 거부 시험, 임시 git 저장소로 Skill 지문·고정 지문 불일치 검출 시험, 실제 저장소에서 두 지문 검사 통과 시험

### S3 `flaky` 기록

- 변경: `scripts/test_artifacts.py`의 `Run`(`finish` 직전 판정, 보고서 `## 불안정 시험` 절, 표준 오류 한 줄, `result_index`의 `passed (flaky)` 표시), `scripts/test-lanes.py`(실패 lane도 `status: failed`로 기록, 통과 lane에 `status: passed`)
- 확인: `scripts/test_artifacts_checks.py`에 실패 뒤 같은 명령 통과 → `flaky`, 다른 소스 지문 → 없음, 실패 이력 없음 → 없음, lane 단위 판정, 판정 오류에도 통과 유지, `test_test_lanes`에 실패 lane 기록 시험
- 이 근거의 한계: 같은 컴퓨터의 이전 기록만 비교, CI 새 runner 재실행은 시도 번호만 기록

### S4 문서

- `docs/research/ci/escaped-bugs.md`와 `docs/research/README.md` 색인
- `docs/guides/development.md` 빠른 검증 절, `docs/guides/test-lanes.md` 결과 절에 `flaky` 기록
- `AGENTS.md` 검증 줄에 push 전 `quick`. 시작 읽기 예산(`.agents/directives/read-budgets.json` startup 여유 4바이트) 때문에 같은 파일의 설명 괄호 한 개 정리로 상쇄, 승인 언급 줄은 미변경

## 최종 확인

- `python scripts/dev-check.py quick` 시간 측정(Linux cloud)
- `python -m unittest` 대상: `test_dev_check`, `test_human_documentation_style`, `test_test_artifacts`, `test_test_lanes`
- `python scripts/test-lanes.py --lane documentation </dev/null`
- `python scripts/check-agent-directives.py`, `check-human-documentation-style.py --all`, `check-markdown-links.py`, `check-plan-state.py`
- Rust 변경 없음: clippy 생략
- Windows 시간 측정([#381](https://github.com/gvm1229/aigent-hive/issues/381), 2026-12-18, 유지관리자 PC Windows 11 Pro, Python 3.12.0, `develop` `9c25e4cb`, 각 1회): `dev-check.py quick` 17.2초(목표 1–3분 안, 종료 0), 문체 검사 `--all` 7.1초(이전 기록 2분 44초), `--changed` 1.0초
  - quick 단계: fmt 6.4초, Markdown 링크 8.8초, 나머지 1초 미만. Linux cloud 4.9초보다 약 3.5배 느리고 차이는 주로 fmt와 링크 검사
  - 한계: 1회 측정, cold cache 미측정, 변경 파일 0개 트리라 문체 단계 대상 없음, `--all` 시간이 크게 줄어든 원인 미조사
