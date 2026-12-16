# 모델 표 받기와 `hive roster models`

이 문서는 설치된 Hive가 서명된 모델 표를 받아 검증하고, 역할마다 쓸 모델을 답하는 방법을 설명.
설계 근거는 [orchestrator Skill 설계](../plans/orchestrator-skill-design.md)의 "모델 표 설계",
"복구 권한과 발행 보호", "받는 쪽 검증", 계획 항목은 [모델 표 계획](../plans/active/0.17.0-model-table.md)의 OV170-156.
보내는 쪽(서명과 게시)은 [모델 표 서명·게시](model-table-signing.md).

쉬운 설명: 모델 표는 "어느 일에 어느 모델을 쓰는지" 적은 목록. Hive는 이 목록을 인터넷에서 받아
도장(전자 서명)이 진짜인지 먼저 확인하고, 통과한 목록만 보관해 씀. 확인을 못 하면 마지막으로
확인했던 목록을 계속 쓰고, 한 번도 받지 못했으면 실행 파일에 든 기본값을 씀.

## 1. 명령

```bash
hive roster models --host claude --role worker --difficulty light --target . --user-root ~ --output json
```

| 옵션 | 뜻 |
| --- | --- |
| `--host` | `claude`·`codex`·`antigravity` 중 하나. 띄우는 세션은 이 호스트의 모델만 사용 |
| `--role` | `orchestrator`·`worker`·`advisor`. 생략하면 세 역할 모두, `worker`는 난이도마다 |
| `--difficulty` | `standard`·`light`·`trivial`. `worker`에만 적용, 다른 역할에는 무시와 안내 |
| `--session-model` | 모델을 지정할 수 없는 호스트에서 세션 모델을 물려받아도 되는지 확인 |
| `--refresh` | 지금 받기. `refresh = "off"`여도, 실패 뒤 15분 안이어도 시도 |

종료 코드: 0 답함, 1 거부(그 역할은 실행 0건), 2 사용법 오류.

답의 모양(줄임):

```json
{
  "status": "ok",
  "table": {"use": "verified", "version": "1.0.3", "trust_epoch": 1, "serial": 3, "expires": "2027-04-15", "expired": false},
  "refresh": {"decision": "run", "result": {"status": "updated", "version": "1.0.3"}, "last_success_unix": 1797000000, "last_failure": null, "mode": "auto"},
  "answers": [{"role": "worker", "difficulty": "light", "model": {"value": "…", "source": "table"}, "effort": {"value": "medium", "source": "table"}, "tier": {"value": 3, "source": "table"}, "spawn_id": "…"}],
  "refusals": [],
  "notices": []
}
```

값마다 붙는 `source`:

| `source` | 그 값을 정한 곳 |
| --- | --- |
| `table` | 받은 표의 `[roles]`·`[difficulty]` |
| `user-roster` | `~/.hive/roster.toml` |
| `project-roster` | 프로젝트의 `.hive/roster.toml` |
| `policy-capped` | `[model_policy.<provider>]`의 `max_tier`로 내린 값 |
| `default` | 실행 파일에 든 `harness/roles/defaults.toml`(씨앗) |
| `session` | `--session-model`로 물려받는 세션 모델 |

`table.use`:

| 값 | 뜻 |
| --- | --- |
| `verified` | 검증한 표 사용 |
| `verified-expired` | 표의 만료일이 지났지만 14일 유예 안. 사용하되 하루 1회 안내 |
| `expired-fallback` | 유예 경과. 씨앗으로 답함. 새 표를 받으면 자동 회복 |
| `seed` | 검증한 표를 한 번도 받지 못함. 씨앗으로 답함 |

## 2. 모델 고르는 순서

위가 이기고, 아래는 위를 느슨하게 못 함.

1. 사용자·프로젝트 `roster.toml`이 그 역할에 직접 적은 모델. 난이도 조정 미적용(사용자가 고른 모델의 말없는 변경 금지)
2. `[model_policy.<provider>]`(아래 3절)
3. 받은 표의 `[roles]`와 `worker`의 `[difficulty]`
4. 표가 없거나 유예가 지났으면 씨앗

규칙:

- 단계(tier)는 1이 가장 강함. 그 호스트에 원하는 단계의 모델이 없으면 더 싼 쪽의 가장 가까운 단계,
  그것도 없으면 더 강한 쪽의 가장 가까운 단계. 바꾼 사실은 `adjustments`에 기록
- 모델이 지원하지 않는 수준(effort)은 지원하는 수준 중 요청보다 낮은 가장 가까운 값으로 내림.
  더 높은 수준으로 바꾸지 않고, 낮은 값이 없으면 거부(`hive.model-effort-unsupported`)
- 정책이 허용한 모델과 호스트의 모델이 하나도 겹치지 않으면 거부(`hive.model-policy-empty`).
  정책 밖 모델로의 말없는 대체 금지
- 직접 적은 모델이 정책에 막히면 거부(`hive.model-policy-conflict`)
- 세션 모델 상속은 정책 안일 때만. 아니면 거부(`hive.model-inherit-refused`)

## 3. 사용자 설정

`~/.hive/roster.toml`(프로젝트 파일에도 `[model_policy]` 가능):

```toml
[model_policy.codex]          # 키는 호스트 이름: claude, codex, antigravity
allowed = ["example-model"]   # 있으면 이 모델만(ID, 별칭, 표시 이름). 빈 목록은 모두 금지
forbidden = []                # 막을 모델
default_tier = 3              # 표의 역할 단계 대신 쓸 기본 단계
max_tier = 2                  # 허용하는 가장 강한 단계(1이 가장 강함)

[model_table]
refresh = "auto"              # "auto"(기본) 또는 "off"
```

- 기본은 비어 있음: Hive가 미리 넣는 제공자별 제한 없음
- 사용자와 프로젝트가 둘 다 적으면 좁히는 쪽으로만 합침: `allowed`는 교집합, `forbidden`은 합집합,
  `max_tier`는 더 엄격한 값, `default_tier`는 프로젝트 값
- `[model_table]`은 사용자 파일에서만 읽기. 프로젝트 파일의 값은 무시하고 안내

## 4. 받는 시점과 주소

- `hive roster models`가 불릴 때, 마지막 성공이 24시간보다 오래면 그 자리에서 1회 시도
- 시간 제한: 전체 8초, 재시도 없음. 실패하면 마지막 검증 표로 답하고 `refresh.last_failure`에 원인 기록.
  실패 뒤 15분 안에는 자동 재시도 없음. 일일 갱신 확인(`hive update --check`)과 무관
- `refresh = "off"`면 요청 0건. `--refresh`일 때만 받기
- 요청에 담기는 것: 아래 고정 주소와 `aigent-hive/<버전>` 사용자 에이전트뿐. 사용자·프로젝트 정보 0건

| 순서 | 주소 | 쓰는 값 |
| --- | --- | --- |
| 1 | `https://registry.npmjs.org/aigent-hive-model-table/latest` | `version` 문자열만 |
| 2 | `https://unpkg.com/aigent-hive-model-table@<버전>/<파일>` | 파일 5개의 바이트 |

파일 5개: `model-tiers.toml`, `manifest.json`, `manifest.json.sig`, `trust.json`, `trust.json.sig`.
버전이 이미 가진 것과 같으면 1번만 요청.

전송 규칙: HTTPS만, 넘김(redirect) 응답은 거부, 200 외의 상태 거부, 파일마다 256 KiB 상한.

### 주소 결정 기록(2026-12-16)

결정: 파일은 unpkg의 정확한 버전 주소, 버전은 npm 등록소의 `latest` 문서. GitHub Release 주소는 받는 쪽에서
쓰지 않음(발행 쪽은 계속 같은 바이트를 게시).

| 확인한 곳 | 방법 | 결과 |
| --- | --- | --- |
| [unpkg 첫 화면](https://unpkg.com/) | 공식 문서 읽기 | 정확한 버전은 고정 주소. "Loose ranges and tags always resolve to the newest matching release, via a redirect to the permanent URL." 범위·태그만 넘김 |
| [unpkg 저장소 README](https://github.com/unpkg/unpkg) | 공식 문서 읽기 | "Ranges and tags (`preact@^10`, `preact@latest`) redirect to the exact version they resolve to." |
| [unpkg about](https://unpkg.com/about) | 공식 문서 읽기 | "There is no uptime guarantee or SLA on the free service." 가용성 보장 없음 |
| `https://unpkg.com/react@18.2.0/package.json` | 실제 요청 1회 | 200, 넘김 없는 직접 응답 |
| [npm 등록소 API](https://github.com/npm/registry/blob/main/docs/REGISTRY-API.md) | 공식 문서 읽기 | `GET /{package}/{version}`, `version`은 "a version number or `latest`". 응답 모양은 따로 적힌 Version 객체(`version` 필드) |
| [GitHub 릴리스 자산 API](https://docs.github.com/en/rest/releases/assets) | 공식 문서 읽기 | "API clients should handle both a 200 or 302 response." |
| `https://github.com/cli/cli/releases/download/v2.40.0/gh_2.40.0_checksums.txt` | 실제 요청 1회 | 302, 다른 호스트 `release-assets.githubusercontent.com`로 넘김 |

이유: 설계는 "다른 호스트로의 넘김 거부". GitHub Release 내려받기 주소는 항상 다른 호스트로 넘겨서 이 규칙과 불일치.
unpkg의 정확한 버전 주소는 넘김 없이 응답. 가용성 보장이 없다는 한계는 받기 실패 때 마지막 검증 표로 답하는
규칙으로 흡수. 무결성의 근거는 주소가 아니라 서명.

## 5. 검증

서명 통과 전에는 어떤 내용도 해석 금지. 규칙은 발행 쪽 참조 검증기 `scripts/model_table_publish.py`의
`verify_package`와 동일.

1. 파일 5개 존재, 각 256 KiB 이하
2. `trust.json`: 실행 파일의 복구 권한 공개 키로 받은 바이트 그대로 서명 확인. 받아들인 신뢰 세대보다 낮으면 거부,
   같은 세대인데 바이트가 다르면 거부
3. `manifest.json`: 그 신뢰 문서의 폐기되지 않은 발행 키 중 하나가 받은 바이트 그대로에 서명했는지 확인.
   다시 직렬화한 바이트는 서명 실패
4. `manifest.json`의 꾸러미 이름, `<신뢰 세대>.0.<일련번호>` 버전, 요청한 버전, 표 지문(SHA-256), 표의 세 필드와 `key_id`
5. 표의 `schema_version`이 1이 아니면 받지 않고 지금 표 유지. 모르는 필드는 무시, 어떤 필드도 실행 금지
6. (신뢰 세대, 일련번호) 쌍이 받아들인 쌍보다 낮으면 거부, 같은 쌍인데 표 지문이 다르면 거부
7. 받을 때 신뢰 문서가 만료됐으면 거부

## 6. 저장 위치와 한 번에 바꾸기

| 경로(사용자 루트 기준) | 내용 |
| --- | --- |
| `.hive/cache/model-tiers/current/` | 마지막으로 검증한 꾸러미 파일 5개 |
| `.hive/cache/model-tiers/staging/`, `previous/` | 교체 도중에만 존재 |
| `.hive/cache/model-tiers/.lock` | 동시에 한 프로세스만 받기·복구 |
| `.hive/state/model-table-trust.json` | 받아들인 가장 높은 (신뢰 세대, 일련번호), 표 지문, 신뢰 문서, `last_attempt_unix`·`last_success_unix`·`last_failure` |

교체 순서: `staging/`에 다섯 파일 쓰기 → 상태 임시 파일 쓰기 → `current/`를 `previous/`로 → `staging/`을 `current/`로
→ `previous/` 삭제 → 상태 파일 이름 바꾸기. 각 단계는 이름 바꾸기 1회.

읽을 때마다 다시 검증하고, 중간에 끊긴 교체를 고침:

- `current/`가 없고 `previous/`가 있으면 되돌림
- 캐시의 쌍이 상태보다 높으면(상태 교체 전 중단) 캐시를 다시 검증한 뒤 상태를 캐시에 맞춤
- 상태 파일이 없거나 손상: 실행 파일의 신뢰 문서부터 다시 검증. 통과한 캐시만 쓰고 상태를 다시 쓰며 안내
- 검증에 실패한 캐시(바뀐 바이트, 낮은 쌍, 나중에 폐기된 키)는 쓰지 않고 삭제. 받아들인 쌍은 유지해 되돌리기 차단

## 7. 실행 파일의 신뢰 뿌리

빌드는 `harness/model-table/`의 `recovery-key.json`·`trust.json`·`trust.json.sig`를 실행 파일에 넣음(`crates/hive-cli/build.rs`).

- 셋 다 없으면 신뢰 뿌리 없이 빌드. `hive roster models`는 요청 0건, 씨앗으로 답하고
  `refresh.decision = "not-configured"`와 이유를 표시(조용한 성공 없음)
- 일부만 있으면 빌드 실패
- 키 생성 뒤 세 파일을 병합하면 다음 출시부터 받기 시작. 신뢰 세대를 올린 뒤에도 다음 출시에서 이 파일을 새 것으로 교체

## 8. 확인한 것과 못 한 것

확인(Windows 11, 이 저장소의 `cargo test`): 시험 키만 사용.

- 받는 쪽 서명 표 시험: 이름·버전·지문 불일치, 다시 직렬화한 바이트, 넘김, 크기 초과, 교체 단계마다의 중단 뒤 일관성,
  신뢰 상태 누락, 나중에 폐기된 키, 만료 유예 안과 밖
- 모델 선택 시험 4건: 출처 표시, 빈 교집합, 미지원 수준 내림, 정책 밖 상속 거부
- 받기 실패 때 마지막 검증 표로 답하고 원인 기록, 요청 주소에 사용자·프로젝트 정보 0건
- 발행 쪽 Python 코드로 서명한 파일(`tests/fixtures/model-table/`)을 Rust 검증기가 통과

못 한 것:

- 실제 키와 실제 게시본: 키가 아직 없어 실제 npm·unpkg에서 받은 적 0회. 넘김 거부는 로컬 시험 서버로만 확인
- macOS·Linux 실행
- unpkg의 장기 가용성: 공식 문서상 보장 없음
