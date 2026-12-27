# 브랜치 규칙

## 장기 브랜치

- `main`: 안정적이고 공개 가능한 기준
- `develop`: 일반 개발과 통합, 검증된 fast-forward direct push 허용

named developer branch 유지 없음.
작업 하나에 브랜치 하나: 최신 `develop`에서 작업 branch 생성(2026-12-11 유지관리자). 작업과 무관한
purpose·snapshot branch 생성 금지.

작업 branch와 명시 승인 예외 branch: 작업 성격 접두사 사용. `feature/`, `fix/`, `release/`, `docs/`,
`test/`, `refactor/`, `build/` 중 가장 좁은 분류 선택. `chore/`는 프로젝트 전체 금지(2026-12-18
유지관리자). `stack/`, `claude/` 같은 agent·model·assistant·사람 이름 접두사 사용 금지.

접두사 없는 이름: `main`·`develop`만 허용. `codex/` 등 도구 기본 제안의 예외 적용 금지.

클라우드 세션이 지정한 `claude/` branch: GitHub 저장소 규칙이 생성 거부(GH013). 사용자 확인 뒤
`fix/<이름>` 등 작업 성격 branch로 push하고 작업 기준 branch로 Pull Request 생성.

`release/staging`: 정식 릴리스 계획에서 별도 사전 운영 환경이 필요하고 사용자가 승인한 경우만
생성. 생성 시 Pull Request·필수 상태 검사·삭제 차단·force-push 차단의 엄격한
ruleset 적용.

## 초기화

1. `main`에서 검토된 초기 프로젝트 커밋 생성
2. 해당 커밋에서 `develop` 생성
3. 두 브랜치를 `origin`에 push

```bash
git init -b main
git add <reviewed-paths>
git commit
git push -u origin main
git switch -c develop
git push -u origin develop
```

## 일반 작업

- 일반 변경은 작업마다 최신 `develop`에서 만든 작업 branch에서 수행하고, 작업이 완료되면 항상 원격(`origin`)에 푸시한 뒤 Pull Request로 `develop`에 병합. 검토가 끝난 PR은 묶어서 함께 병합하고, 그 커밋의 전체 실행이 끝날 때까지 다음 병합 금지. 병합 커밋은 PR마다 하나. 세션 역할·병렬 작업: [개발 작업 방식](../../.agents/directives/references/development-workflow.md)
- 검증된 fast-forward direct push는 계속 허용
- `develop`의 Pull Request·필수 상태 검사 강제 없음
- 모든 변경 branch는 먼저 `develop`으로 병합
- 작업이 완료되어 `develop`에 병합된 작업 branch는 로컬·원격 모두 삭제해 항상 `main`과 `develop` 두 브랜치만 남기는 것을 목표로 함
- `main` 대상 Pull Request의 head는 항상 `develop`
- 안정 릴리스는 검증된 `develop → main` Pull Request로만 반영
- `release/` 문서·후보 branch도 `main` 직접 병합 금지, `develop` 통합 뒤 최종 PR 사용
- `main` 직접 일반 커밋 금지
- 작업 branch 밖의 다른 branch는 특정 작업에 대한 사용자 명시 승인이 있을 때만 예외적으로 생성

## Push 안전

```bash
git status --short --branch
git remote -v
```

- 대상 remote와 ref 확인
- history rewrite는 명시 요청 때만 수행
- force push가 필요하면 `--force-with-lease`만 사용
- `main`, `develop`, 활성 릴리스 `release/staging` 삭제 금지

## 이름 검사와 설치

```sh
python scripts/branch-name.py check refactor/hive-foundations
python scripts/branch-name.py create refactor/example
python scripts/branch-name.py rename refactor/example refactor/new-name
python scripts/branch-policy.py install-hooks
python scripts/branch-policy.py install-hooks --apply
python scripts/branch-policy.py install-hooks --apply --set-identity
python scripts/branch-policy.py hooks-status
```

- `branch-name.py`: 이름만 검사하는 도구(2026-12-23 분리). 커밋 신원을 담거나 읽지 않아 개인정보 보호 플러그인이 켜진 세션에서도 실행 목적.
  허용 이름은 `.github/branch-policy-ruleset.json`에서 읽기, CI의 `ruleset --check`가 훅 규칙과 일치 확인
- `branch-policy.py`: 커밋 신원·AI 표시 검사와 훅 설치. 훅은 사본 한 파일로 실행되므로 이름 검사도 유지
- `check`: 접두사와 Git 문법 검사. `create`: 명시 승인된 작업의 새 브랜치 생성
- `install-hooks`: 미리 보기(설치할 훅 `paths`, 바꿀 설정 `config`, `--set-identity`가 필요한 이름·주소 `needs_set_identity`),
  `--apply`: 훅 4개(`reference-transaction`·`pre-push`·`pre-commit`·`commit-msg`) 설치와 저장소 설정 `user.useConfigOnly=true`
- `--set-identity`: 요청할 때만 저장소 설정 `user.name`·`user.email`에 유지관리자 신원 기록
- 훅 검사 범위:
  - `pre-commit`: 브랜치 이름(분리된 HEAD면 생략), `git var`의 작성자·커밋한 사람 신원. 커밋 객체 생성 전 거부, 신원이 없으면 고치는 명령 안내
  - `commit-msg`: `#` 주석 줄을 뺀 메시지의 AI 작성 표시·AI 공동 작성자 줄·세션 링크
  - `reference-transaction`: 이름 확인 뒤 브랜치가 새로 가리킬 커밋 중 브랜치·태그·원격 추적 참조에 없는 커밋 검사.
    `cherry-pick`·`rebase`·`merge`·`commit --amend`·`--no-verify`도 브랜치 이동 전 거부
  - `pre-push`: 내보낼 범위(`<local> --not --remotes`, 원격 값이 로컬에 있으면 그 값도 제외)의 커밋 검사
- `hooks-status`·`dev-check.py quick` 첫 단계: 훅 사본·훅 4개·`user.useConfigOnly` 확인. 환경 변수 `CI`가 있으면 생략
- 기존 훅·사용자 `core.hooksPath` 발견 시 보존과 수동 통합 안내, 덮어쓰기 제외
- 검사기는 Git 내부 훅 디렉터리에 사본 설치, 작업 브랜치 전환으로 원본이 사라져도 검사 유지
- 설치 사본이 이 검사기의 예전 판이고 기존 훅이 모두 이 검사기가 만든 연결 파일 그대로면 자동 갱신.
  그 밖의 다른 내용 사본은 자동 덮어쓰기 거부, 검토 후 갱신. 예전 Hive 경로 연결과 `current`를 실행하던 예전 `pre-commit`은 이관
- 사본 수동 갱신: `git diff --no-index .git/hooks/hive-branch-policy.py scripts/branch-policy.py`로 차이 검토,
  원본을 그 경로에 복사, `install-hooks` 미리 보기의 빈 `paths`로 일치 확인
- 값이 그대로인 참조 재기록(`git pack-refs`, 자동 `git gc`)은 규칙 밖 기존 이름도 통과. 새로 만들기·옮기기는 거부
- 로컬 참조 검사: 변경 확정 전 거부, 게시 검사: 로컬 이름과 다른 원격 목적지도 검사
- `dev-check.py quick`: push 전 1–3분 빠른 검사. `dev-check.py pre-push`: 이름 검사 후 기존 전체 시험 실행
- 원격 규칙 정본: `scripts/branch-policy.py`; `.github/branch-policy-ruleset.json`은 생성 결과
- 로컬 훅의 우회 가능성 때문에 GitHub 이름 규칙과 PR 검사 병행
- Git 2.45.1의 직접 `git branch -m`은 참조 훅 우회 가능. 이름 변경은 `rename` 도구 사용, 우회된 이름의 커밋·게시도 별도 거부
- 소스 개발 도구에 한정, 소비자 프로젝트에 소스 규칙 자동 설치 제외
