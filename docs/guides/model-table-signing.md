# 모델 표 서명·게시 유지관리자 절차

이 문서는 모델 표(`harness/roles/model-tiers.toml`)를 서명해 게시하는 장치의 사용법과,
유지관리자만 할 수 있는 수동 단계를 순서대로 설명. 설계 근거는
[orchestrator Skill 설계](../plans/orchestrator-skill-design.md)의 "모델 표 설계"와
"복구 권한과 발행 보호", 계획 항목은 [모델 표 계획](../plans/active/0.17.0-model-table.md)의 OV170-155.

쉬운 설명: 모델 표는 "어느 역할에 어느 모델을 쓰는지" 적은 목록. 설치된 Hive가 이 목록을
인터넷에서 받을 때, 중간에 누가 바꿔치기하지 못하게 도장을 찍어 보냄. 도장이 서명(Ed25519라는
방식의 전자 서명)이고, 도장을 찍는 비밀 값이 비밀 키, 도장이 진짜인지 확인하는 값이 공개 키.

## 1. 키 세 종류

| 키 | 보관 장소 | 서명하는 것 | 서명하지 못하는 것 |
| --- | --- | --- | --- |
| 복구 권한 키 | GitHub 밖 오프라인 매체, 유지관리자만 | 신뢰 문서 `trust.json` | 모델 표(평소 사용 0회) |
| 발행 키(사용 중) | GitHub Environment `model-table-signing`의 비밀 값 | 서명 대상 문서 `manifest.json` | 신뢰 문서, 키 폐기, 신뢰 세대 변경 |
| 발행 키(대기) | 오프라인 매체 | 사용 중 키를 바꾼 뒤의 `manifest.json` | 위와 동일 |

복구 권한 키만 신뢰 문서를 바꿀 수 있어서, 발행 키가 새어 나가도 그 키로 대기 키를 폐기하거나
신뢰 세대를 올리는 일은 거부 대상. 이 거부의 확인은 시험
`tests/conformance/contracts/test_model_table_publish.py`의 `TrustTests`.

## 2. 파일 형식

저장소에 두는 파일(`harness/model-table/`):

| 파일 | 내용 | 작성자 |
| --- | --- | --- |
| `publishers.json` | 병합 허용 계정(`publishers`), 유지관리자(`maintainers`), 승인 필수 여부(`require_approval`) | 저장소에 있음 |
| `recovery-key.json` | 복구 권한 공개 키 | 유지관리자(3절) |
| `trust.json` | 신뢰 문서 | 유지관리자(3절) |
| `trust.json.sig` | `trust.json` 바이트에 대한 복구 권한 키의 서명(base64) | 유지관리자(3절) |

`trust.json` 필드:

```json
{
  "expires": "2028-12-20",
  "issued": "2026-12-20",
  "min_serial": 1,
  "recovery_key_id": "mt-recovery-2026",
  "revoked_key_ids": [],
  "schema": "hive.model-table.trust/v1",
  "signing_keys": [
    {"key_id": "mt-2026-a", "public_key": "<base64 32바이트>", "status": "active"},
    {"key_id": "mt-2026-b", "public_key": "<base64 32바이트>", "status": "standby"}
  ],
  "trust_epoch": 1
}
```

`recovery-key.json` 필드: `schema`(`hive.model-table.recovery-key/v1`), `key_id`, `public_key`(base64 32바이트).

게시되는 꾸러미 파일(npm과 GitHub Release에 같은 바이트):

| 파일 | 내용 |
| --- | --- |
| `model-tiers.toml` | 표 원본 그대로 |
| `manifest.json` | 서명 대상 문서. 필드 `schema`, `package`, `version`, `trust_epoch`, `serial`, `published`, `expires`, `key_id`, `table_sha256`, `source_commit`(병합 커밋), `workflow_sha256` |
| `manifest.json.sig` | `manifest.json` 바이트 그대로에 대한 Ed25519 서명 64바이트의 base64 |
| `trust.json`, `trust.json.sig` | 그 표를 서명한 신뢰 세대의 문서와 서명 |
| `package.json` | npm 전용. `scripts`·`bin`·의존성 없음 |

설계와 다른 두 가지 결정과 이유:

- 버전은 `<trust_epoch>.0.<serial>`. 첫 세대에서는 설계대로 `1.0.<serial>`. 세대가 바뀐 뒤에도
  이미 게시된 npm 버전과 겹치지 않게 하려는 것
- 꾸러미에 `trust.json`과 서명도 포함. 목적은 복구 권한이 새 신뢰 세대를 발행했을 때 Hive 출시 없이
  설치본까지 전달. 받는 쪽은 실행 파일에 든 복구 권한 공개 키로 이 문서를 먼저 검증

## 3. 처음 한 번: 키 만들기와 등록

### 3.1 키 생성(오프라인 PC)

쓸 수 있는 키가 하나도 없을 때(분실 포함)는 아래 명령 하나로 3.1과 3.2를 함께 처리. 인터넷이 필요
없으므로 네트워크를 끊고 실행 가능. 키 이름은 전에 쓰지 않은 것으로 지정.

```bash
python3 scripts/model_table_new_keys.py --out-dir <저장소 밖 폴더> --recovery-id mt-recovery-2026-2 --active-id mt-2026-c --standby-id mt-2026-d
```

- 비밀 키 파일 3개를 지정한 폴더에, 서명까지 끝난 공개 파일 3개를 `harness/model-table/`에 생성. 화면에는 공개 값만 표시
- 신뢰 세대 + 1, 옛 발행 키는 폐기 목록에 추가. 저장소 안 폴더, 이미 있는 키 파일, 쓴 적 있는 키 이름은 거부
- 복구 권한 키가 바뀌므로 새 표를 받으려면 새 Hive 설치 필요
- 이어서 같은 PR에서 표의 `key_id`를 새 사용 중 키로, `serial` + 1과 두 날짜도 갱신

한 단계씩 만드는 방법:

네트워크를 끊은 PC에서 저장소 사본의 도구로 세 키를 만듦. 도구는 표준 Python만 사용.

```bash
python scripts/model_table_publish.py keygen --key-id mt-recovery-2026 --out /media/offline-a/mt-recovery-2026.key
python scripts/model_table_publish.py keygen --key-id mt-2026-a --out /media/offline-a/mt-2026-a.key
python scripts/model_table_publish.py keygen --key-id mt-2026-b --out /media/offline-b/mt-2026-b.key
```

- 각 명령의 결과: 비밀 키 파일(32바이트 값의 base64 한 줄) 생성과 공개 키 출력. 이미 있는 파일은 덮어쓰기 거부
- 비밀 키 파일을 저장소, 클라우드 동기화 폴더, 대화창, 이슈에 두기 금지
- 복구 권한 키와 대기 키는 서로 다른 오프라인 매체에 보관

### 3.2 신뢰 문서 작성과 서명

1. 출력된 공개 키로 2절 형식의 `recovery-key.json`과 `trust.json`을 `harness/model-table/`에 작성.
   `expires`는 `issued` + 2년 권장
2. 오프라인 PC에서 서명:

   ```bash
   python scripts/model_table_publish.py trust-sign --trust harness/model-table/trust.json --key-file /media/offline-a/mt-recovery-2026.key
   ```

   `trust.json.sig`가 생기고 출력의 `recovery_public_key`가 `recovery-key.json`의 값과 같은지 확인
3. 서명 뒤 `trust.json`을 한 바이트도 고치지 않음(줄 끝 문자 포함). 고치면 다시 서명
4. 세 파일을 `feature/` branch의 PR로 `develop`에 병합. 빌드가 이 세 파일을 실행 파일의 신뢰 뿌리로 포함
   (`crates/hive-cli/build.rs`, 일부만 있으면 빌드 실패). 그 출시부터 설치본의 받기 시작

### 3.3 GitHub Environment 등록

저장소 `Settings` → `Environments` → `New environment` → 이름 `model-table-signing`.

- `Deployment branches and tags`: `Selected branches and tags` → `develop` 하나만
- `Required reviewers`: 유지관리자 계정. 실행마다 승인 대기 후 진행
- Secret `MODEL_TABLE_SIGNING_KEY`: 사용 중 키 파일의 한 줄 그대로. 등록 뒤 PC의 사용 중 키 파일 삭제
- Variable `MODEL_TABLE_KEY_ID`: 사용 중 키의 이름(표의 `key_id`와 같아야 함)
- Variable `MODEL_TABLE_WORKFLOW_SHA256`, `MODEL_TABLE_SIGNER_SHA256`: 3.4절의 값

### 3.4 workflow 지문 변수

서명 job은 실행 중인 workflow 파일과 서명 코드 파일의 지문(SHA-256)이 유지관리자가 적어 둔 값과
같을 때만 키 사용. `develop`의 최신 커밋에서 실행:

```bash
git switch develop && git pull --ff-only
python scripts/model_table_publish.py fingerprint
```

출력의 두 값을 같은 이름의 Environment 변수에 저장. 아래 파일 중 하나라도 바뀌면 병합 뒤 다시
계산해 저장해야 하며, 그 전의 서명 실행은 지문 불일치로 서명 0건과 실패.

- `.github/workflows/model-table-publish.yml`
- `scripts/model_table_publish.py`, `scripts/model_table_ed25519.py`, `scripts/sync-role-models.py`

### 3.5 branch 규칙과 필수 검사

`Settings` → `Rules` → `Rulesets`에서 `develop` 대상 ruleset에 추가:

- `Require a pull request before merging`, 승인 1명, `Require review from Code Owners`
- `Require status checks to pass`: `Model table update rule`(workflow `model-table-check.yml`)

`.github/CODEOWNERS`가 표, 서명 코드, 세 workflow, `harness/model-table/`을 유지관리자 검토 대상으로
지정. 위 규칙이 켜져야 효력이 생김.

### 3.6 npm 꾸러미 이름과 신뢰 게시

1. 꾸러미 이름 확정. 현재 값은 설계의 가칭 `aigent-hive-model-table`(`model-table-publish.yml`의
   `PACKAGE_NAME`과 `scripts/model_table_publish.py`의 `PACKAGE_NAME`). 바꾸면 두 곳을 함께 바꾸고 3.4절 다시 실행
2. 꾸러미를 먼저 만듦. 신뢰 게시는 npm에 이미 있는 꾸러미에만 설정 가능
   ([npm trust](https://docs.npmjs.com/cli/v11/commands/npm-trust), 2026-12-22 확인). `npm login` 뒤 빈 자리용
   버전 `0.0.0`을 한 번 직접 게시. Hive는 서명 없는 버전을 거부하므로 설치본에는 영향 없음
3. 신뢰 게시 설정. 계정의 2단계 인증과 npm 11.15.0 이상 필요

   ```bash
   npm trust github aigent-hive-model-table --file model-table-publish.yml --repo gvm1229/aigent-hive --env model-table-signing --allow-publish
   ```

4. 3번은 첫 게시 직전에 실행. 설정한 뒤 2일 안에 첫 게시가 성공하지 않으면 설정이 만료되어 다시 만들어야 함
   ([trusted publishers](https://docs.npmjs.com/trusted-publishers), 2026-12-22 확인)
5. 장기 npm 토큰을 workflow에 넣기 금지

## 4. 평소 흐름

| 단계 | 무엇이 일어나는가 |
| --- | --- |
| 표 변경 | 주간 `role-models-sync.yml`이 표를 고치면 `serial` + 1, `published` = 오늘, `expires` = 오늘 + 120일을 함께 바꾼 `build/role-models-sync` 브랜치와 "처리 필요" 이슈 생성. 세션이 PR 생성 |
| 만료 방지 | 주간 `model-table-renew.yml`이 만료 30일 안이면 세 줄만 바꾼 `build/model-table-renew` 브랜치와 "처리 필요" 이슈 생성. 세션이 PR 생성 |
| 필수 검사 | `model-table-check.yml`: 표가 바뀌면 `serial` = 기준 + 1, `published` 후퇴 금지, `expires` = `published` + 120일. 갱신 branch는 세 줄 밖 변경 0줄 |
| 승인 | 허용 계정이 병합하고, 서명 직전 Environment에서 유지관리자가 승인. 처음 보는 모델 계열이 든 PR은 유지관리자가 직접 병합 |
| 검증 job | 비밀 값 없이 표, `defaults.toml` 일치, 신뢰 문서 서명, 허용 목록 확인 |
| 서명 job | 아래 확인을 모두 통과해야 서명. 하나라도 다르면 서명 0건과 실패 |
| 게시 | GitHub Release `model-table-<버전>`에 파일 5개, 이어서 npm 게시. 각각 내려받은 바이트를 다시 검증 |

서명 전 확인 목록:

- 계기가 `develop` push이고 workflow 경로가 `.github/workflows/model-table-publish.yml@refs/heads/develop`
- 대상 커밋이 `develop`에 포함되고, 그 커밋을 병합 커밋으로 가진 PR이 정확히 1개, 병합 완료
- 병합 계정이 `publishers`에 포함. `require_approval`이 켜져 있으면 작성자가 아닌 허용 계정의 승인 검토도 필요(현재 값: 끔)
- 새 모델 계열이면 병합 계정이 `maintainers`에 포함
- 표 지문 = 병합 커밋의 표 지문 = 검증 job이 넘긴 지문
- workflow 지문과 서명 코드 지문 = Environment 변수
- 갱신 규칙을 병합 커밋의 첫 부모와 비교해 다시 확인
- 신뢰 문서의 서명자가 복구 권한 키, 만료 전, 키가 폐기 목록에 없음, 비밀 값의 공개 키 = 신뢰 문서의 공개 키

실패한 실행의 게시: 검증·서명 job이 실패하면 뒤 job이 시작되지 않아 게시 0건. GitHub Release가
성공하고 npm 게시만 실패하면 Actions 화면의 `Re-run failed jobs`로 npm job만 다시 실행.

## 5. 정기 키 교체

1. 대기 키를 사용 중으로 바꾸고 새 대기 키를 만든 `trust.json`(같은 `trust_epoch`이면 거부되므로
   `trust_epoch` + 1)을 3.2절대로 복구 권한 키로 서명
2. 같은 PR에서 표의 `key_id`를 새 사용 중 키로 바꾸고 `serial` + 1과 두 날짜 갱신
3. 병합 전에 Environment의 `MODEL_TABLE_SIGNING_KEY`와 `MODEL_TABLE_KEY_ID`를 새 키로 교체
4. 다음 Hive 출시에서 실행 파일의 신뢰 문서를 새 것으로 교체(OV170-156)

## 6. 키가 새어 나갔을 때 복구 순서

발행 키 유출:

1. Environment에서 `MODEL_TABLE_SIGNING_KEY` 즉시 삭제(새 서명 중단)
2. 오프라인 PC에서 새 `trust.json` 작성: `trust_epoch` + 1, 유출 키를 `revoked_key_ids`에 넣고
   `signing_keys`에서 제거, 대기 키를 `active`로, 새 대기 키 추가. 복구 권한 키로 서명
3. 같은 PR에서 표의 `key_id`를 대기 키로 바꾸고 `serial` + 1. 일련번호는 이어서 써도 됨:
   받는 쪽은 (신뢰 세대, 일련번호) 쌍으로 비교하므로 새 세대의 표가 옛 세대의 아주 큰 일련번호보다 앞섬
4. 새 사용 중 키를 Environment에 등록, `MODEL_TABLE_KEY_ID` 갱신, 병합 → 게시
5. 게시된 버전이 `<새 세대>.0.<serial>`인지 확인
6. 다음 Hive 출시에서 실행 파일의 신뢰 문서 교체

복구 권한 키 유출이나 분실: 이 장치 안에서는 복구 불가. 새 복구 권한 공개 키를 담은 Hive 출시가
유일한 수단.

## 7. 아직 확인하지 못한 것

- 실제 GitHub Actions 실행: 키와 Environment 등록 전이라 서명·게시 job 실행 0회.
  키가 없으면 검증 job이 `recovery-key.json` 누락으로 실패(조용한 성공 없음)
- unpkg 가용성: 공식 문서상 보장 없음. 받는 쪽은 npm 등록소 `latest`와 unpkg 정확한 버전 주소를 쓰기로
  결정(OV170-156, [모델 표 받기](model-table-receiving.md) 4절). GitHub Release 내려받기 주소는 다른 호스트로
  넘기므로 받는 쪽에서 쓰지 않지만, 같은 바이트의 게시는 확인용으로 유지

결정: `require_approval`은 끔(유지관리자 2026-12-22). 허용 계정이 하나뿐이고 GitHub이 자기 PR 승인을 막아
켜 두면 서명을 항상 거부하기 때문. 대신 병합 계정 확인과 Environment의 실행별 승인을 유지. 같은 이유로 3.5절의
`develop` 승인 1명 규칙도 유지관리자가 둘 이상일 때만 추가. 허용 계정이 늘면 다시 켤 것
