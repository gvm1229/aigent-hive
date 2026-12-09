# 프로젝트 목록과 카드

다른 프로젝트 지식(하위 기능 Apollon)의 첫 단계. 0.17.0 개발 중 안내.
설계: 다른 프로젝트 지식 설계의 PR-A(목록·카드). 저장·조회 `--project`, 이전·훅 안내는 다음 단계.

## 목록이란

- Hive가 아는 프로젝트의 이름표 모음. 새 저장소 없이 기존 지식 모음 등록부 `~/.hive/config/collections.yml` 재사용
- 항목: 안정 id, 표시 이름, 별칭(최대 5개), 폴더들(원래 폴더와 worktree·복사본), `.hive/` 여부
- Markdown 전역 위키가 켜진 경우에만 사용. 꺼져 있으면 아무것도 바꾸지 않고 거부
  - 이유: 목록은 지식 저장소의 등록부라서 목록을 고칠 때마다 공유 검색 색인(`~/.hive/index/hive.sqlite3`)도 새로 만듦. 위키를 끄면 Hive는 이 색인을 일부러 지우고 계속 없는 상태로 둠. 그래서 목록 작업은 사용자가 끈 색인을 되살리는 일이 됨. Notion 백엔드에는 로컬 Markdown 저장소가 없음
  - 나중에 `hive setup --scope user`로 위키를 켜면 설정 적용 직후 이미 등록된 모든 프로젝트의 목록 항목과 카드를 만듦. 실패해도 설정은 그대로 성공

## 등록

```text
hive project register --target <폴더> [--id <이름>] [--alias <별칭>]... [--output json]
hive project list [--output json]
```

- 자동 등록: `hive setup --scope project`, 프로젝트 갱신(`hive project upgrade --apply --user-root`), 업데이트 뒤 첫 실행. 같은 등록 경로 재사용, 중복 없음
- `.hive/` 프로젝트: `hive setup`과 같은 첫 기록 등록 경로
- `.hive/` 없는 폴더: 사용자 루트에만 기록, 폴더 안 파일 0개. 공개 범위 `project-private`
- 정체(id) 근거: git 첫 커밋(root commit). 경로는 근거에서 제외
  - 같은 저장소의 worktree·복사본(예: `-e2e-fix`, `-pdf` 폴더): 같은 프로젝트의 폴더로 추가
  - 첫 커밋이 같은 서로 다른 프로젝트 둘(템플릿 복제·fork): 합치지 않고 `blocked`, `--id`로 이름 지정 요청
  - git 기록 없는 폴더: `--id` 필수
- 별칭: 3글자 이상, 한글은 2글자 이상(예: `오리레키`). 대소문자 무시·단어 단위 일치. 다른 프로젝트의 별칭·id와 겹치면 `blocked`
- 원래 폴더가 사라진 `.hive/` 없는 프로젝트를 새 폴더에서 다시 등록하면 이동으로 처리

## 카드

- 위치: `~/.hive/index/project-cards/<collection_id>.json`. 다시 만들 수 있는 파생 상태
- 내용: 목적(README 첫 단락), 스택(manifest 이름), 디자인 근거 파일, DB 스키마 파일·`migrations` 폴더, 프로젝트 Skill·MCP 서버 이름, 주요 지침 파일
- 경로·이름·짧은 요약만 기록. 파일 원문·비밀 없음. 글자는 기존 비밀 패턴 검사 통과분만
- 근거 파일 해시와 지문 기록. 해시가 바뀌면 다음 목록 확인·등록 때 다시 생성
- 망가진 카드: `~/hive-backups/`에 백업, `~/.hive/quarantine/`로 격리 뒤 다시 생성
- 목록에서 빠진 프로젝트의 카드: Hades 자동 정리가 삭제. 일반 명령 시작 때 한 번에 최대 100개, 정리가 실패해도 명령은 계속. 목록 갱신 때도 삭제

## 되돌리기 주의

- 등록부 형식 번호는 그대로 1. 폴더 이동·worktree를 기록하지 않은 등록부는 이전과 같은 바이트
- 폴더를 추가로 기록한 등록부(`extra_locators`)는 이전 0.17 시험판이 읽지 않고 명확한 오류로 거부. 조용한 손실 없음
- 새 폴더를 기록하기 전마다 등록부를 `~/hive-backups/<날짜>-catalog-move-…`에 자동 백업
- 이전 시험판으로 되돌릴 때: `hive storage backup list`로 그 백업 확인 뒤 `hive storage backup restore --id <백업>`으로 등록부 복원. 복원하지 않으면 이전 시험판의 지식 명령이 등록부 오류로 멈춤
