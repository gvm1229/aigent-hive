# 갱신 행렬 밤 실행(CI 기반 작업)

> Plan version: 없음(제품 버전과 별개인 CI 기반 작업)
> Scope: infrastructure
> State: 2026-12-18 구현 완료, PR #382 검토 대기

- 진입: 0.11.0→0.16.1 갱신 실패가 사용자에게 도달(2026-12-15 보고). 옛 버전 갱신 행렬이 시험판 게시 뒤에만 돌아 출시 전 발견 실패. 유지관리자 요청(2026-12-18): 대표 옛 정식판(0.10.1·0.11.0·0.13.1·0.16.1) × 세 운영체제 행렬의 매일 밤 자동 실행
- 집계 제외: `PLAN.md`의 `Active fragments`에 등록하지 않는 문서. 0.17.0 출시 기준 수(현재 170)와 완료율 변화 없음(`scripts/check-plan-state.py` 결과 동일)
- 소유 범위: [`.github/workflows/update-matrix.yml`](../../.github/workflows/update-matrix.yml), [`scripts/update-matrix/`](../../scripts/update-matrix/), [갱신 행렬 문서](../architecture/update-matrix.md), [`tests/conformance/release/test_update_matrix.py`](../../tests/conformance/release/test_update_matrix.py)
- 손대지 않는 파일: `.github/workflows/ci.yml`, 출시 작업 파일(`release*.yml`, `public-test-acceptance.yml`), `scripts/dev-check.py`·`scripts/test-artifacts.py`·`scripts/test-lanes.py`, `PLAN.md`·`CURRENT.md`(병렬 세션 조정자 담당)
- 승인 범위: 작업 브랜치 `build/update-matrix-nightly`, develop 대상 PR 생성까지. 병합·main 반영은 조정자 몫

## 결정

| 항목 | 결정 | 이유 |
| --- | --- | --- |
| 시작 | `schedule`(매일 18:17 UTC, 한국 03:17) | 출시 작업과 겹치지 않는 시간, 정각 혼잡 회피 |
| 범위·저장소 | 기존 `nightly` 단계, `public-test` 고정 | 단계 한도 12작업 300실행(PR #503에서 Codex·Claude 호스트 칸 추가로 작업당 14 → 25실행), 새 비밀값 불필요 |
| 후보 | 작업 안에서 `npm view aigent-hive dist-tags.test` | 게시된 번호 시험판만 대상. 번호 시험판이 아니면(`X.Y.Z-test.N` 외) 조용히 건너뜀 |
| 중복 방지 | 판정을 낸 `nightly`·`public-test` 실행(밤 실행·수동 시작 모두)이 `update-matrix-nightly-<버전>` 표시 묶음을 남기고, 다음 밤 실행은 같은 이름의 만료 전 묶음이 있으면 칸 없이 성공 종료 | 같은 바이트의 재실행 낭비 방지. 실패 판정도 표시: 같은 실패의 매일 반복 대신 문제 글 하나와 `gh run rerun --failed` 안내 |
| 표시 조회 실패 | 건너뛰지 않고 실행 | 놓친 검사보다 무료 실행 한 번이 나음 |
| 실패 알림 | 밤 실행의 계획·판정 실패나 취소 때 `update-matrix` 표시 문제 글 하나를 열거나 갱신(본문 교체 + 실행 링크 댓글) | 유지관리자 PC가 꺼져 있어도 GitHub 알림으로 도달 |
| 문제 글 내용 | 후보 버전, 실행 링크, 통과 못 한 칸 목록(최대 50줄, 줄마다 300자). 절대 경로는 `<path>`, 토큰 모양 문자열은 `<redacted>` | 공개 저장소. 비밀값·개인 경로 노출 금지 |
| 수동 시작 | `python scripts/update-matrix/request.py --start-nightly` | main 반영 전에도 한 명령. 작업 트리를 건드리지 않고 `origin/develop` 위에 요청 커밋 하나를 만들어 `test/update-matrix-run/nightly-<버전>-<시각>`로 푸시 |

- 제약: GitHub은 기본 브랜치(`main`)의 작업 파일로만 `schedule`을 실행. `main`은 정식판 출시 때만 바뀌므로 밤 실행은 다음 정식판(0.17.0) 뒤부터 작동. 그 전에는 수동 시작 명령 사용
- 버린 방안
  - 캐시 키로 확인 기록: 7일 미사용 시 지워져 같은 버전을 다시 돌림
  - 실패 판정은 표시 없이 매일 재실행: 고정된 실패면 매일 12작업 낭비
  - 통과 시 문제 글 자동 닫기: 요청 범위 밖. 통과 확인 뒤 닫기는 조정자 몫

## 단계

1. **N1 계획 저장**(선행 없음): 이 문서. 확인: `python scripts/check-plan-state.py`가 `criteria: 170`, `status: valid`
2. **N2 요청 해석**(N1 뒤): `request.py`
   - `resolve()`에 `schedule` 추가: 값 `{"scope": "nightly", "package_version": <test 태그>}`로 `validate()` 그대로 적용. 출력에 `skip`·`skip_reason` 추가(다른 시작 방식은 `skip=false`)
   - 건너뜀: test 태그가 번호 시험판이 아님, 또는 `verified(<버전>)`이 실행 번호를 돌려줌
   - `verified()`: `gh api -X GET repos/<저장소>/actions/artifacts -f name=update-matrix-nightly-<버전>`, 만료 안 된 묶음의 `workflow_run.id`. 명령 실패 시 `None`
   - `--start-nightly [--dry-run] [--remote origin] [--base develop]`: test 태그 조회 → 같은 `validate()` → `git fetch <remote> <base>` → 임시 색인으로 요청 파일 하나만 더한 트리·커밋(`git commit-tree`) → 브랜치 이름을 `scripts/branch-policy.py check`로 확인 → 푸시 → 브랜치·삭제 명령 출력
   - 확인: 단위 시험(일정 해석, 건너뜀 두 경우, 조회 실패 시 실행, 시작 명령의 커밋 트리에 요청 파일 하나만, 잘못된 태그 거부)
3. **N3 판정 결과 파일**(N2 뒤): `aggregate.py --failures-json <경로>`로 `{passed, package_version, counts, failures}` 저장. 기존 요약 출력 그대로
4. **N4 문제 글**(N3 뒤): 새 `scripts/update-matrix/nightly_issue.py`
   - 입력: 결과 JSON(없으면 계획 단계 실패 문구), 실행 주소, 저장소
   - 동작: 표시 `update-matrix` 생성(이미 있으면 무시) → 열린 문제 글 검색 → 있으면 본문 교체·댓글, 없으면 생성
   - 확인: 경로·토큰 가림, 줄 수·길이 상한, 기존 글 갱신 대 새 글 생성 분기 단위 시험(가짜 `gh` 실행기)
5. **N5 작업 파일**(N2–N4 뒤): `schedule` 추가, 동시성 그룹 `update-matrix-schedule`, 계획 단계 `skip` 출력과 건너뜀 요약, 칸·판정의 `skip` 조건, 판정 뒤 `nightly`·`public-test` 표시 묶음 업로드(`overwrite: true`), `report` 작업(`issues: write`, 밤 실행 실패·취소 때만). GitHub 호스트 실행기만, `secrets.` 참조 없음(`github.token`만)
   - 확인: 작업 파일 모양 시험 갱신, actionlint
6. **N6 문서**(N5 뒤): [갱신 행렬 문서](../architecture/update-matrix.md) 6장에 밤 실행·main 제약·수동 시작 명령·문제 글
7. **N7 실제 확인**(N6 뒤): `--start-nightly`로 수동 실행 한 번, 실행 번호를 PR에 기록, 판정 뒤 브랜치 삭제. `schedule` 실행 자체와 문제 글 생성은 main 반영 전 증명 불가(미증명으로 기록)
   - 결과(2026-12-18): `--start-nightly --base build/update-matrix-nightly`, 후보 `0.17.0-test.23`, 실행 [50211982552](https://github.com/gvm1229/aigent-hive/actions/runs/50211982552) 12작업 전부 성공(02:46–02:55 UTC, 약 9분), 판정 성공, `update-matrix-nightly-0.17.0-test.23` 표시 묶음 생성, `verified_run()` 실제 조회에서 이 실행 번호 반환(test.22는 없음), 통과라서 `report` 작업 건너뜀
   - 남은 일: 요청 브랜치 삭제. 이 cloud 세션의 GitHub 프록시가 브랜치 삭제 거부(HTTP 403), 조정자 몫

## 완료 조건

- `tests/conformance/release/test_update_matrix.py` 통과, actionlint 통과
- 수동 밤 단계 실행 한 번의 실행 번호 기록
- develop 대상 PR `build(ci): run the update matrix nightly` 생성, 병합 전 정지
