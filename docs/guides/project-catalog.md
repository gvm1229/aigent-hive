# 프로젝트 목록과 카드

다른 프로젝트 지식(하위 기능 Apollon) 안내. 0.17.0 개발 중 안내.
설계: 다른 프로젝트 지식 설계의 PR-A(목록·카드), PR-B(저장·조회 `--project`), PR-C(자리 옮기기·훅 안내·rot 연결).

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
- 권장 복원 경로: 복원 미리 보기 결과의 AI 에이전트 프롬프트(`data.agent_prompt`)로 AI 에이전트가 백업과 지금 등록부를 비교해 필요한 변경만 반영
- CLI 복원은 덮어쓰기라 백업 뒤 바꾼 내용의 손실 가능성. 복원 전 지금 파일 자동 백업

## 자리 옮기기(rehome)

- 잘못된 곳에 저장된 사실을 옮기는 정리 제안. `hive knowledge optimize plan` 결과의 `rehome` 항목
- 제안 대상
  - 목록 프로젝트 하나만 이름으로 말하는 전역 사실(예: `오리레키의 카드 색은 남색`)
  - 사용자 전체에 해당하는 말투의 프로젝트 전용 사실(예: `모든 프로젝트`, `all projects`)
  - 다른 목록 프로젝트 하나만 말하는 프로젝트 사실
- 선택지: 저장할 때와 같은 3개. 전역 Hive 지식, 이 프로젝트(또는 이름을 말한 목록 프로젝트), 둘 다. 권장안이 첫째
- 검토 파일 한 줄: `{"action": "rehome", "claim_ids": ["<claim-id>"], "scope": "global|project|both", "project": "<이름>"}`
  - `project`를 빼면 그 사실의 프로젝트, 그다음 `--target` 프로젝트 사용
  - 계획에 없는 사실도 같은 방법으로 옮기기 가능. 목록 이름이 들어 있지 않아도 뜻으로 판단해 이름을 말한 프로젝트로 옮김. 같은 검사 적용: 없는 사실·폐기된 사실·scan 사실은 거부, 기록 0건
- `optimize apply`는 초안만 만듦. 사용자 승인 뒤 `optimize adopt`가 옮김. 승인이 없으면 저장소 변경 0
- 옮길 때: 먼저 지식 폴더 전체를 `~/hive-backups/`에 백업. 새 자리에는 같은 키 교체 규칙으로 기록. 원래 사실은 폐기 표시만 붙여 남기고 새 사실을 가리킴
- 되돌리기: 옮기기 직전에 복원 기록을 남김. adopt 결과의 `operation_id`로 `hive knowledge optimize restore --operation <id> --confirm-optimize-restore yes` 실행 시 사실 파일이 옮기기 전 바이트 그대로 돌아옴. 그사이 옮긴 사실이 바뀌었으면 아무것도 바꾸지 않고 거부
- 목록이 없을 때(위키 꺼짐·Notion 백엔드·등록된 프로젝트 없음): 프로젝트가 필요한 제안은 건너뛰고 계획의 `project_checks_skipped`에 이유 기록. 프로젝트로 옮기는 검토는 이유와 함께 거부, 기록 0건

## 훅 안내 한 줄

- Claude Code 요청 훅은 지금처럼 전역 지식과 현재 프로젝트 지식만 붙임. 다른 프로젝트 사실은 제외
- 요청문에 현재 프로젝트가 아닌 목록 프로젝트 이름이 나오면 안내 한 줄만 추가
  - 예: ``Catalog project `shopfront` is named in this prompt; its knowledge is not included here. If needed, run `hive knowledge retrieve --project shopfront`.``
  - 이름 일치: 단어 단위, 대소문자 무시, 3글자 이상(한글 2글자 이상). 이름 뒤 한국어 조사 허용(`shopfront의`, `오리레키는`)
  - 여러 프로젝트가 같이 쓰는 이름은 안내 제외. 한 줄에 최대 3개
  - 목록이 없으면 안내 없음

## rot 연결

- `optimize plan`이 목록을 읽어 프로젝트 쪽 오래된 지식을 알림. 읽기만 함
  - `project-folder-missing`: 기록된 폴더가 모두 사라진 프로젝트의 사실. `--project <이름>` 조회는 계속 가능. 옮긴 폴더 다시 등록, 옮기기, 폐기 중 선택
  - `orphan-project-facts`: 목록에서 빠진 지식 모음에 남은 사실. 옮기기 또는 폐기
  - `project-card-source-missing`: 카드가 가리키는 근거 파일이 지워진 프로젝트. `hive project list`가 카드를 다시 만듦
  - 다른 오래된 지식 항목도 한 프로젝트의 사실이면 설명 끝에 `[project <이름>]` 표시
- 규칙 검사(`--rules yes --target <폴더>`): 그 폴더의 지침 파일은 그 프로젝트 규칙과 전역·공유 규칙하고만 비교. 다른 프로젝트 전용 규칙은 비교 대상에서 제외
