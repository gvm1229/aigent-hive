# 기능과 하위 기능의 소속

- 범위: 0.15.0 개발 소스의 공개 최상위 명령과 내장 Skill 전수. 하위 기능은 기능 입구의 이름표, 실행 권한이나 새 제품명 아님
- 명령 열의 기존 하위 명령도 같은 소속. 모든 하위 기능의 `summon`은 공통 봉투 입구, `hive hades plan`은 삭제 없는 prune 미리보기
- 표시 공통: `--help`·`--version`. 내부 `__*` 명령은 사용자 입구 밖
- 정본: `harness/subfunctions.toml`의 자료형 표, `python scripts/generate-subfunctions.py`로 Rust·Skill·표 생성, `--check`로 일치 확인
- 하위 기능 입구: 정본 이름·별칭 명시 요청 전용, 일반 작업 문장은 기존 기능별 Skill 사용. 실제 호스트 선택 성공률 미검증

| 정본 | 맡는 일 | CLI 명령 | Skill |
| --- | --- | --- | --- |
| athena | 계획·검증 | `roster`, `judge`, `report`, `release`, `discord` | `athena`, `autonomous-workflow`, `multi-goal`, `advisor`, `run` |
| artemis | 조사·진단 | `doctor`, `check-target`, `route` | `artemis`, `research-best-practices`, `quick-answer` |
| hephaistos | 구현 | `role`, `agent`, `run`, `loop` | `hephaistos`, `ai-slop-cleaner`, `custom-subagent-create`, `ship` |
| apollon | 지식 | `knowledge`, `source-wiki`, `index` | `apollon`, `knowledge-capture`, `knowledge-recall`, `knowledge-manage` |
| eileithyia | 설정·갱신 | `setup`, `install`, `update`, `project`, `workspace`, `migration` | `eileithyia`, `user-setup`, `project-setup`, `product-update`, `project-refresh`, `project-transition`, `amend-directive` |
| poseidon | 조율 | `orchestration`, `session`, `overclock`, `hook`, `policy`, `summon`, `msg`, `stop` | `poseidon`, `team-execution`, `orchestrator`, `orchestrator-cloud`, `overclock` |
| demeter | 글쓰기 | `prompt`, `korean` | `demeter`, `humanize-kor`, `prompt-refine` |
| aither | 사용량 관리 | `usage`, `usage-guard` | `aither`, `usage-guard` |
| hades | 정리 | `storage`, `prune`, `uninstall` | `hades` |
| aphrodite | 디자인 | `design` | `aphrodite`, `design-curate` |

## 역할 기본값과 이전

- 모델 ID 정본: `harness/roles/defaults.toml`의 `[providers.codex.roles.<역할>]`·`[providers.claude.roles.<역할>]`. 기존 6개 역할의 모델·수준 유지
- 역할 JSON의 `roster-default`: 내장 정본 참조. 원본 지문 검증 뒤 구체 모델로 해석, 실제 투영과 승인에는 구체 모델의 재계산 지문 사용
- 기존 사용자 JSON의 고정 모델: 기존 방식 그대로 읽기, 파일 자동 수정 없음. 새 참조와 같은 구체 모델·수준인 기존 역할은 같은 호스트 파일과 정의 지문
- 사용자 선택: 전역 `~/.hive/roster.toml` 위에 프로젝트 `.hive/roster.toml` 필드별 적용. 작업마다 재읽기, 알 수 없는 필드 거부. 기존 사용자 파일의 자동 이전·삭제 없음. 단 0.17.0-test.8 이전의 옛 `[gods]` 표는 별칭으로 읽고 `hive update`(사용자)·`hive project sync`(프로젝트)가 `[sub_functions]`로 이름만 변경([OV170-072](../research/overhaul/OV170-072.md))

```toml
[workspace]
provider = "codex"

[roles.hive-routine-implementer]
model = "gpt-6.1-sol"
effort = "low"

[sub_functions]
hades = "hive-routine-implementer"
```

- 위 예시는 명시적 사용자 선택 형식, 계정의 해당 모델 지원 증명 아님. `hive roster check`의 공식 호스트 자료 검사와 실제 왕복 수용 필요
- `hive roster --target <프로젝트> --user-root <홈> --output json`: 병합된 구성. `check --role <역할> --capabilities <자료.json>`: 호스트가 전달한 버전·도움말·로그인 상태·모델/수준·훅 자료의 일치 검사
- 호스트 자료의 출처 인증·실제 모델 실행 증명 제외, 검사만으로 활성화 불가. Gemini 0.35.3의 정확한 수준과 공식 구독 상태 미검증 조합 거부
- `hive summon <역할|하위 기능> --task <내용|@프로젝트파일> ...`: 기본 미리보기·지문, 외부 서명 Plan 권한과 Prepare 사건을 전달한 경우만 비활성 봉투 게시. 전체 인자는 `hive summon --help` 참조
- 사건·head 확정 뒤 task·inbox 게시, 확정 실패 시 미참조 봉투 게시 없음. 호스트의 head 확인·별도 실행 권한·typed receipt 확인 전 모델 호출 불가
- 현재 기본 비활성. [OV150-001](../research/overhaul/OV150-001.md)의 실제 Claude Stop→Codex→반환 미검증, OV150-011 왕복 수용 미완료

## 하위 기능 알림

- 하위 기능마다 고유 테마 색, 알림에 그 색 사용. Horizon Zero Dawn에서 착안 가능(Hephaistos 보라, 죽음의 신에 맞춘 Hades 빨강), 게임의 아이콘 복사 금지
- 알림의 역할 줄은 하는 일을 글자 그대로 표시. 사용자가 이름을 외우지 않고 설명을 읽어 이해하는 목적
- 꾸밈을 지원하는 호스트(Claude 모드 등): 화면의 밝은·어두운 모드를 따르는 색 상자. Claude 데스크톱 앱 상자는 하위 기능 색의 굵은 테두리 전체(유지관리자가 얇은 테두리 대신 선택)
- 꾸밈을 못 쓰는 호스트(Codex·Antigravity 등): 앞뒤 `---` 구분선으로 나머지 응답과 떨어뜨린 깔끔한 Markdown 알림

## 자동 정리와 외부 원본

- Hive가 스스로 만든 임시 항목(Git 작업 트리, staging·scratch 폴더, 시험·빌드 출력, 은퇴한 설치 이미지, 목록에서 빠진 프로젝트 카드)은 쓰임이 끝나는 즉시 기본 자동 정리, 별도 정리 명령 불필요. 사용자 자료·보관 기간 안의 백업·사용 중인 항목 유지
- 이 자동 정리는 Hades 소속: 사용자가 Hades를 부르지 않아도 실행, 무언가 지운 정리마다 지운 항목 전부를 적은 Hades 알림. Hades 호출 시 대기 중 정리 항목 표시와 같은 정리의 즉시 실행
- Aphrodite 추천 디자인 Skill 묶음: 설치 때 내려받지 않고 원본 그대로 동봉. 유지관리자가 지시 충돌 판정과 매주 원본 동기화를 한곳에서 검증
- `ai-slop-cleaner`: oh-my-claudecode `ai-slop-cleaner`·hallmark 원본을 고정 commit으로 동봉하고 매주 추적·교체. Hive 덮어쓰기 파일과 사용자가 기록한 선호가 원본보다 항상 우선
- 검증된 외부 Skill 공통: 원본 문구 그대로 동봉, 라이선스 조건 준수, Hive 수정은 별도 덮어쓰기 파일. 출처 링크는 최소화해 SKILL.md 밖의 LICENSE·README·docs에만
