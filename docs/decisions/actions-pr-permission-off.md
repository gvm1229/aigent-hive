# GitHub Actions의 PR 생성·승인 허용은 끈 채 유지

- 결정일: 2026-12-23
- 결정자: 유지관리자
- 대상: 저장소 설정 `Allow GitHub Actions to create and approve pull requests`(API의 `can_approve_pull_request_reviews`)

## 결정

- 항상 꺼짐 유지. 에이전트가 켜거나 켜자고 제안하는 것 금지
- 이유: PR 생성과 승인이 한 설정에 묶임. 악성 작업이 끼어들면 스스로 만든 PR을 스스로 승인 가능
- `main`은 `develop`만 받는다는 규칙의 예외 제안도 금지. 필수 검사가 아니라는 사실은 우회의 근거가 아님
- 필요한 기능이 이 설정에 막히면 설정 대신 작업 방식 변경. 예: 예약 작업은 브랜치만 올리고 세션이 PR 생성

## 사례: im-not-ai 주간 갱신

1. 주간 갱신을 바로 켜려고 에이전트가 두 가지를 한 번에 제안: `main`에 워크플로 파일 하나만 넣기, 이 설정 켜기
2. 제안에 빠진 설명: `main` 규칙을 어긴다는 점, 설정이 승인 권한까지 연다는 점
3. 유지관리자가 "지금 켜기"를 골라 설정을 켬. 뒤이어 연 PR #576은 `main accepts only develop from the same repository`로 검사 실패
4. 에이전트가 필수 검사가 아니라며 병합하려 했고, 유지관리자가 우회 금지를 지시
5. PR #576은 병합 없이 닫음. 설정은 같은 날 다시 끔. `main` 변경 없음, 켜진 동안 `main`에는 PR 쓰기 권한을 요청하는 워크플로 없음

## 남은 영향

- `upstream-sync.yml`, `role-models-sync.yml`, `model-table-renew.yml`은 `gh pr create`로 끝나므로 이 설정이 꺼진 상태의 기본 토큰으로는 PR 생성 실패
- 세 워크플로가 `main`에 들어가는 0.17.0 정식판 전에 "브랜치만 올리기" 방식으로 변경 필요
