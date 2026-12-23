# GitHub Actions의 PR 생성·승인 허용은 끈 채 유지

- 결정일: 2026-12-23
- 결정자: 유지관리자
- 대상: 저장소 설정 `Allow GitHub Actions to create and approve pull requests`(API의 `can_approve_pull_request_reviews`)

## 결정

- 항상 비활성 유지. 에이전트가 켜거나 켜자고 제안하는 것 금지
- 이유: PR 생성과 승인이 한 설정에 묶임. 악성 작업이 끼어들면 스스로 만든 PR을 스스로 승인 가능
- `main`은 `develop`만 받는다는 규칙의 예외 제안도 금지. 필수 검사가 아니라는 사실은 우회의 근거가 아님
- 필요한 기능이 이 설정에 막히면 설정 대신 작업 방식 변경. 예: 예약 작업은 브랜치와 이슈를 올리고 세션이 PR 생성

## 사례: im-not-ai 주간 갱신

1. 주간 갱신을 바로 켜려고 에이전트가 두 가지를 한 번에 제안: `main`에 워크플로 파일 하나만 넣기, 이 설정 켜기
2. 제안에 빠진 설명: `main` 규칙을 어긴다는 점, 설정이 승인 권한까지 연다는 점
3. 유지관리자가 "지금 켜기"를 골라 설정을 켬. 뒤이어 연 PR #576은 `main accepts only develop from the same repository`로 검사 실패
4. 에이전트가 필수 검사가 아니라며 병합하려 했고, 유지관리자가 우회 금지를 지시
5. PR #576은 병합 없이 종료. 같은 날 설정 해제. `main` 변경 없음, 켜진 동안 `main`에는 PR 쓰기 권한을 요청하는 워크플로 없음

## 예약 작업의 대안

유지관리자 결정(2026-12-23): 브랜치만 올리면 PR 필요 여부를 놓칠 수 있어 GitHub 이슈를 함께 사용

- 대상: `upstream-sync.yml`, `role-models-sync.yml`, `model-table-renew.yml`. 공용 도구 `scripts/sync-notice.py`
- 변경 있음: 브랜치를 올리고 `sync-pr-needed` 라벨의 이슈 하나 생성(유지관리자 담당 지정, PR 만들기 링크 포함). 다음 주에도 남아 있으면 같은 이슈 갱신과 댓글 알림
- 열린 PR 있음: 세션이 더한 커밋을 지우지 않도록 브랜치 유지, 이슈에 PR 번호 표시
- 변경 없음: 열린 이슈 자동 종료
- 실패: 같은 이슈로 알림. 원본 하나를 읽지 못한 경우도 포함
- 정식판 전: 열린 이슈의 처리 또는 보류 이유 확인([정식판 관문](../../.agents/directives/references/stable-plan-gate.md))
- 예약 실행 시작: 세 워크플로가 `main`에 들어가는 0.17.0 정식판부터
