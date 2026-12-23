# OV170-244 overclock의 macOS·Windows 차이 조사 의뢰

> 작성: 2026-12-23, macOS 지휘 세션
> 대상: 유지관리자의 Windows PC에서 여는 조사 세션
> 상태: Windows 쪽 원인 미확정

- 쉬운 요약: overclock은 사용자가 켜면 동시에 일하는 작업자 수 제한을 잠시 푸는 기능. macOS에서는 켜기에 성공한 뒤에도 세 번째 작업자 거부. 유지관리자의 기억으로는 Windows에서 문제없이 작동. 두 결과가 다른 이유를 Windows의 실제 기록으로 확인하는 의뢰
- 풀 질문: **Windows에서 overclock이 켜진 동안 Hive가 네 번째 작업자 자리를 실제로 내주었는가? 그렇다면 macOS와 무엇이 달랐는가?**
- "켜졌다는 답"과 "제한이 풀린 것"은 서로 다른 사실. macOS에서도 켜기 자체는 성공

## 1. macOS에서 일어난 일

환경: Claude 데스크톱 앱 Code 탭(Claude Code 2.1.354), Hive 소스 저장소(`hive-source.json`이 있는 이 저장소), 사용량 보호 `auto`, 5시간 한도 3–4%·주간 23% 사용. 시각은 모두 KST.

| 시각 | 판 | 한 일 | 결과 |
| --- | --- | --- | --- |
| 12-21 18:36 | 시험판 24번 | `hive overclock on` | 거부 `hive.overclock-blocked`: "consumer setup is forbidden in the Hive source workspace" |
| 12-22 11:03:04 | 시험판 25번 | `--user-root` 없이 `overclock on` | 거부 `hive.overclock-blocked-usage`: "Hive source usage requires the authenticated global --user-root" |
| 12-22 11:03:15 | 시험판 25번 | 사용량 전달 뒤 `--user-root ~`로 `overclock on` | **성공** `hive.overclock-on`, 240분 |
| 12-22 11:03:41 | 시험판 25번 | 자리 2개가 찬 상태에서 세 번째 `session slot claim` | **거부** `hive.slot-usage-limit`: "overclock is on, and the usage measurement is trusted for 2 slots now and 2 are held" |
| 12-22 11:20 | 고친 개발 빌드 | 같은 예약 | 성공, `measurement_cap: null`, 자리 3개 점유 |
| 12-22 12:22 | - | 임대 갱신 중단 | overclock 종료 `lease-expired`, 최대 작업자 3명 |

macOS에서도 네 번째 작업자는 실제 확인 0회. 수정(#554)은 시험판 26번부터 포함.

## 2. macOS에서 확인한 원인

1. 데스크톱 앱은 상태 줄(화면 아래에서 사용량을 받아 Hive에 넘기는 기능) 미실행. 당시 측정은 에이전트가 앱의 `get_usage` 답을 옮기는 "전달"뿐
2. 시험판 24·25번은 전달한 값을 덜 믿어 작업자를 2명으로 제한(`relayed_max_slots` 기본 2)
3. 같은 판의 overclock은 이 제한을 "측정 신뢰 상한"으로 보고 풀지 않음(`crates/hive-cli/src/usage_control/automatic.rs`의 `measurement_cap`·`kept_cap`)

운영체제 분기: 이 판단이 든 `overclock.rs`, `session/slot.rs`, `usage_control/automatic.rs`·`relay.rs`·`auto_mode.rs`의 현재 코드에서 Windows·macOS를 나누는 `cfg` 조건 0건. 코드 검색 결과일 뿐 Windows에서 실행한 증거는 아님.

### 판마다 달라지는 동작(코드 기준)

| 판 | 소스 저장소의 `overclock on` | overclock 중 작업자 상한 |
| --- | --- | --- |
| 23번 이하 | 명령 없음 | - |
| 24번 | 항상 거부 | 일반 Hive 프로젝트: 전달 측정이면 2, 직접 측정이면 상한 없음 |
| 25번 | 가능 | 전달 측정이면 2, 직접 측정이면 상한 없음 |
| 26번 이상 | 가능 | 전달·직접 모두 상한 없음 |

"상한 없음"에도 사용량 정지, 디스크 여유 10%, 모델별 한도, 길이를 모르는 한도의 상한은 유지. 26번 이상의 성공은 수정의 결과라서 두 운영체제 차이의 증거로 부적합.

## 3. Windows에 대해 지금 아는 것

- 2026-12-16: Windows 데스크톱 앱에서도 상태 줄 미실행 1회 확인([OV170-244 기록](OV170-244.md))
- 2026-12-21: Windows 데스크톱 앱, 시험판 24번에서 하위 에이전트·새 세션 시작이 `hive.usage-unknown-automatic`으로 거부. 그래서 Claude 사용량 보호를 `auto`에서 `hard-cap`으로 임시 변경([재현 기록](../../plans/active/usage-measurement-and-variability-audit.md) 2.3)
- overclock 코드는 2026-12-21 02:34에 `develop`에 병합, 시험판 24번부터 포함. 그전의 여러 작업자 실행은 이 기능과 무관
- Windows에서 overclock이 성공한 시각·판·폴더·명령 결과: 이 세션에는 기록 없음

## 4. 원인 후보와 가르는 증거

모두 가설. 후보가 여러 개 겹칠 가능성도 있음.

| 후보 | 왜 가능한가 | 맞다면 보일 증거 |
| --- | --- | --- |
| A. 터미널에서 실행 | 상태 줄의 직접 측정에는 2명 제한 없음 | 당시 터미널 세션, `sensor_id`가 `claude-statusline`인 측정 파일, `measurement_cap: null` |
| B. Hive 자리 예약 없이 작업자 시작 | 숫자 상한은 `hive session slot claim`만 검사. 24번의 지휘 Skill은 소스 저장소에서 코드가 검사하지 않는 손글씨 폴더 장부를 안내 | 작업자 세션은 4개 이상인데 `claim` 기록 없음, `.agents/work/orchestrator/slots/slot-N/task.md`만 존재 |
| C. `hard-cap`이 다른 막힘을 제거 | 훅의 시작 거부가 사라져 overclock 덕분으로 오해할 가능성. 전달 측정의 2명 제한은 `hard-cap`에서도 유지 | 설정 변경 직후부터 시작 성공, B와 같은 `claim` 부재 |
| D. Codex로 지휘 | Codex는 Hive의 직접 측정 대상이라 전달 제한 부재 | 지휘 기록의 `host`가 `codex` |
| E. 클라우드 세션 사용 | 클라우드 작업자는 이 PC의 자리 예약과 무관 | 작업자가 클라우드 세션 또는 `cloud-worker` 이슈 |
| F. 켜기 성공만 확인 | 작업자가 2명 이하이면 제한에 도달 불가 | 끝 기록의 `peak_workers`가 2 이하 |
| G. 수정된 판 사용 | 26번 이상 또는 #554가 든 개발 빌드 | 당시 `hive --version` |
| H. 실제 운영체제 차이 | 코드 검색에서 놓친 차이 | 아래 5.2에서 같은 판·같은 측정 종류인데 macOS와 다른 결과 |

## 5. 조사 순서

### 5.1 먼저 기록 확인(읽기 전용)

1. 유지관리자에게 물을 것 하나: overclock이 잘 되던 때가 대략 언제, 어느 폴더, 어느 앱(데스크톱·터미널·Codex)이었는지. 답을 기다리는 동안 아래 진행
2. 현재 상태 저장

```powershell
hive --version
hive usage-guard status --output json
hive overclock status --target <저장소> --user-root $HOME --output json
hive session slot status --target <저장소> --user-root $HOME --output json
```

3. 끝 기록 읽기. `started_at`, `ended_at`, `end_reason`, `peak_workers` 확인
   - 소스 저장소: `<주 저장소>\.agents\work\orchestrator\record\overclock-history\`
   - 일반 Hive 프로젝트: `<프로젝트>\.hive\runtime\orchestrator\overclock-history\`
   - 90일이 지난 기록은 자동 정리 대상
4. 자리 기록 읽기: 같은 폴더의 `generations`, `slots`, `done`과 손글씨 장부 `.agents\work\orchestrator\slots\`
5. 세션 기록에서 실제 명령 찾기. Claude는 `$HOME\.claude\projects\`, Codex는 `$HOME\.codex\sessions\`의 `.jsonl`. 문서를 읽은 내용이 아닌 **실행한 명령과 그 답**만 증거로 사용
   - 찾을 말: `overclock on`, `hive.overclock-on`, `hive.overclock-blocked`, `session slot claim`, `hive.slot-claimed`, `hive.slot-usage-limit`, `measurement_cap`
6. 그 시각의 작업자 세션 수, 종류(로컬·하위 에이전트·클라우드), `hive` 판, 사용량 보호 방식을 한 표로 정리

기록만으로 4절의 후보가 정해지면 5.2는 생략 가능.

### 5.2 기록으로 부족할 때만 재현

원칙: 실제 장부와 설치판을 건드리지 않도록 시험판 25번을 따로 받고, 저장소를 새 폴더에 복제. 이 준비와 `status` 두 명령은 macOS에서 실행해 확인(현재 설정 파일을 읽고 정상 답). Windows에서는 미확인.

```powershell
$W = Join-Path $env:TEMP "hive-overclock-compare"
New-Item -ItemType Directory -Path $W
npm install --ignore-scripts --no-audit --no-fund --prefix $W aigent-hive@0.17.0-test.25
git clone https://github.com/gvm1229/aigent-hive.git "$W\clone"
Get-ChildItem "$W\node_modules\@aigent-hive" -Recurse -Filter "hive*.exe"
```

찾은 실행 파일을 `$H`, 복제 폴더를 `$C`로 두고 데스크톱 앱 세션에서 순서대로 실행. `<id>`와 `<pid>`는 그 Claude 세션의 번호와 살아 있는 프로세스 번호.

1. 앱 도구 `mcp__ccd_session_mgmt__get_usage`의 JSON 답을 고치지 않고 파일로 저장한 뒤 전달. 120초 동안만 유효하므로 2–4의 명령이 거부되면 새로 전달

```powershell
$OutputEncoding = [System.Text.UTF8Encoding]::new($false)
Get-Content usage.json -Raw -Encoding UTF8 | & $H usage relay --host claude --source ccd.get_usage --session-id <id> --process-id <pid> --stdin-json --target $C --user-root $HOME --output json
```

2. 지휘권 만들기: `& $H session slot takeover --target $C --host claude --session-id <id> --process-id <pid> --generation 0 --user-root $HOME --output json`
3. 켜기: `& $H overclock on --for 10m --target $C --user-root $HOME --output json`
4. 자리 네 개 예약. `compare-1`부터 `compare-4`까지 이름만 변경, **작업자 세션 시작 금지**

```powershell
& $H session slot claim --target $C --user-root $HOME --host claude --session-id <id> --process-id <pid> --generation 1 --task compare-1 --size small --difficulty standard --model claude-opus-5-6 --output json
```

5. 켜진 상태의 `overclock status`에서 `data.workers`의 `measurement_cap`, `effective_cap`, `usage_guard_state` 기록
6. 끄기: `& $H overclock off --target $C --user-root $HOME --output json`

macOS에서 확인한 값: `measurement_cap` 2, 세 번째 예약 `hive.slot-usage-limit`. 단, macOS는 실제 저장소와 `auto` 방식이었고 작업 크기는 `large`.

| 실험 | 바꾸는 것 하나 | 코드로 예상한 결과 |
| --- | --- | --- |
| 1 | 데스크톱 앱, 전달 측정, 지금의 보호 방식 | 세 번째 거부 |
| 2 | 터미널, 상태 줄의 직접 측정 | 네 번째까지 성공 |
| 3 | 실험 1과 같고 판만 26번 | 네 번째까지 성공 |

실험 1이 Windows에서 세 번째·네 번째까지 성공하면 후보 H의 강한 증거. 이때 답의 `source_confidence`가 정말 전달 값인지 먼저 확인. 플러그인 모드나 상태 줄의 직접 측정이 섞이면 다른 결과 가능.

### 5.3 지킬 것

- 실제 저장소의 자리·세대·overclock 기록 수정 금지, 사용량 보호 방식 변경 금지. 다른 값이 필요하면 유지관리자에게 질문
- 실제 저장소에서 overclock 켜기 금지. 위 재현은 복제 폴더 안에서만
- 대화 원문, 토큰, 개인 경로를 보고서에 옮기기 금지. 명령, 결과 코드, 시각, 숫자만 기록
- 코드 수정 금지. 결함을 찾으면 재현 방법과 함께 보고
- 끝나면 `$W` 폴더 삭제 전 내용 확인

## 6. 돌려줄 보고

새 파일 `docs/research/overhaul/OV170-244-windows-result.md`를 만들어 [계획의 OV170-244 항목](../../plans/active/0.17.0-orchestrator-skill.md)에 링크하고 `develop` 대상 PR로 제출.

1. 한 줄 결론: 후보 A–H 중 무엇인지와 확신 정도. 증거가 없으면 "확인 불가"
2. 비교 표

| 항목 | macOS | Windows |
| --- | --- | --- |
| Hive 판 | 시험판 25번 | |
| 앱과 지휘 호스트 | 데스크톱 앱, Claude | |
| 폴더 종류 | Hive 소스 저장소 | |
| 사용량 보호 방식 | `auto` | |
| 측정 종류 | 에이전트 전달 | |
| `overclock on` 결과 코드 | `hive.overclock-on` | |
| `measurement_cap` | 2 | |
| Hive가 내준 최대 자리 | 2(고친 빌드에서 3) | |
| 실제 동시 작업자 수와 시작 방법 | 로컬 세션 3 | |
| 첫 거부 코드 | `hive.slot-usage-limit` | |

3. 근거: 기록 파일 종류, 시각, 결과 코드
4. 고칠 것이 있는지. 특히 B가 맞다면 "자리 예약 없이 시작한 작업자는 제한도 기록도 없음"이 별도 결함인지 판단
5. 확인하지 못한 것
