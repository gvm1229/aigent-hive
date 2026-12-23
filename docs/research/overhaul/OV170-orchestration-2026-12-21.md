# 0.17.0 마무리 지휘 계획(overclock 제안, 2026-12-21)

> 기준: `develop` `48b7dbcb3`, 설치판 `0.17.0-test.24`, 이 기록 작성 컴퓨터 macOS
> 상태: 제안. overclock은 유지관리자가 켜라고 한 뒤에만 켬

## 1. 브랜치 현황

`main`·`develop` 말고 원격 브랜치 약 105개 중 `develop`에 없는 커밋이 있는 브랜치는 4개뿐. 나머지는 모두 병합이 끝난 옛 브랜치(정리 대상).

| 브랜치 | PR | 상태 | 판단 |
| --- | --- | --- | --- |
| `refactor/single-agent-prompt` | #532 | CI 전부 통과, 검토 없음 | 오늘 들어온 프롬프트 생성기 두 벌(#528·#529)을 한 곳으로 합침. 인계 파일의 "구조 변경 금지"와 겹치는지 유지관리자 판단 필요 |
| `docs/ov170-209-224-complete` | #530 | 초안, 문서 검사 통과 | OV170-209·OV170-224 완료 기록. 초안 해제 뒤 병합하면 두 항목 완료 |
| `docs/ov170-231-import-lifecycle-plan` | #535 | CI 진행 중 | OV170-231 등록. #530과 `PLAN.md`·`CURRENT.md` 생성 구획이 겹치므로 #530 뒤 다시 생성 |
| `test/update-matrix-run/nightly-0.17.0-test.23-…` | 없음 | 행렬 실행 요청용 | 병합 대상 아님. 정리 대상 |

## 2. 먼저 풀어야 할 장애

1. **overclock·작업자 자리 기록이 소스 저장소에서 거부.** `hive overclock status`와 `hive session slot status --target .`가 둘 다 `consumer setup is forbidden in the Hive source workspace`(`hive.overclock-blocked`, `hive.slot-record-blocked`)로 실패. 소스 orchestrator Skill은 이 자리 기록을 전제로 하므로 지금은 자리 확보(`claim`) 불가. 해결 방법 두 가지: (가) 소스 작업공간에서도 자리 기록·overclock을 허용하는 결함 수정 항목 등록, (나) 이번에는 자리 기록 없이 지휘 세션이 손으로 자리 수를 지킴
2. **사용량 보호 급한 수정이 계획 항목 번호 없음.** 인계 파일 2.2는 "0.17.0에 넣음"이지만 `HIVE:PLAN-STATE`에 없음. 작업자에게 주기 전 항목 등록 필요
3. **이 PC의 사용량 측정이 `usage-unknown`.** 지금 규칙에서는 자동 작업 시작이 막힐 수 있음(사용량 보호 급한 수정의 바로 그 증상)

## 3. 작업 묶음(겹치는 파일 없이 나눔)

| 자리 | 작업 | 바꾸는 곳 | 장소 | 규모 |
| --- | --- | --- | --- | --- |
| 작성 1 | 사용량 보호 급한 수정(끊긴 선 3개와 "모름이면 통과" 규칙) | `crates/hive-cli/src/usage_guard_tools/`, `crates/hive-cli/src/main.rs`의 `usage` 연결 | cloud | 중형 |
| 작성 2 | OV170-231 가져오기 수명 갱신 | `crates/hive-wiki/src/bundle_store.rs`, 새 `bundle_lifetime_merge.rs`, 전송 안내 | cloud | 중형 |
| 작성 3 | OV170-088 → 089 → 090·103 갱신 경로(순서대로, 한 자리) | `crates/hive-cli/src/update*`, `project_upgrade/` | cloud + CI | 대형 |
| 작성 4(overclock일 때만) | 2.1의 (가) 소스 작업공간 자리 기록 허용 | 자리 기록·overclock 진입 검사 | cloud | 소형 |
| 작성 0(먼저) | OV170-233 커밋 작성자를 커밋 전에 강제(훅·`user.useConfigOnly`) | `scripts/branch-policy.py`, `scripts/dev-check.py` | 이 Mac + CI | 소형 |
| 작성 5 | OV170-232 사용량 감시기 macOS·Linux 지원(launchd·systemd 자동 시작, 프로세스 신원, 데스크톱 통로 확인) | 새 `crates/hive-cli/src/usage_monitor/os/` | cloud + macOS·Linux CI, 이 Mac 실제 확인 | 대형 |
| 읽기 1 | #532 검토(구조 변경 금지 위반 여부, 프롬프트 바이트 보존) | 읽기만 | 지휘 세션 | 소형 |
| 읽기 2 | 병합 끝난 옛 브랜치 목록 작성(삭제는 승인 뒤) | 읽기만 | 지휘 세션 | 소형 |

OV170-232 추가로 독립 작성 작업이 4개 이상. overclock이면 작성 1·2·3·5를 동시에, 기본 상한 3이면 작성 5를 작성 2 뒤로. 작성 4(소스 작업공간 자리 기록 허용)는 overclock 켜기의 전제

## 4. 순서

0. 지휘 세션: OV170-233을 먼저 끝내 이 Mac의 잘못된 작성자 커밋 재발 차단
1. 지휘 세션: #530 초안 해제·병합 → #535 생성 구획 다시 만들어 병합 → 사용량 보호 급한 수정 항목 등록
2. 작성 1·2·3(overclock이면 4까지) 동시 시작. 병합은 한 줄로, 먼저 끝난 순서
3. 작성 1 병합 뒤 번호 시험판 `0.17.0-test.25` 공개(OV170-230 수정 포함 확인)
4. `local-task` 이슈로 Windows PC 설치(백업 먼저) → OV170-230 24시간 측정 시작(기한 2026-12-27 15:00 KST), Claude 데스크톱 앱 하위 에이전트 시작 확인 뒤 `hive usage-guard set --mode auto --tool claude`로 되돌림
5. 작성 3 끝난 뒤: OV170-185·186(Codex·Antigravity 실제 호스트, PC), OV170-174 최종 수용, OV170-008 자율 시나리오
6. 마지막: OV170-162 출시 자격 시험판 → OV170-009 → OV170-010. 정식판 tag·`main` 통합은 유지관리자 승인

## 5. overclock 운영 조건

- 켜는 것은 유지관리자가 명시적으로 말한 뒤에만(`hive overclock on`, 기본 4시간, 최대 24시간). 지금은 2.1 때문에 켜기 자체가 거부 상태
- 켜진 동안 10분마다 `hive overclock renew`. 사용량 보호 멈춤·디스크 10% 바닥·모델 제한은 그대로 적용
- 끝나도 실행 중인 작업자는 계속. 새 자리만 기본 상한으로 돌아감

## 인계 파일 작업 시작 전 준비 순서(2026-12-21 갱신)

인계 파일의 긴 작업 목록은 지휘(`orchestrator`)·자율 진행(`autonomous-workflow`)·overclock에 의존. 준비 상태와 순서:

| 기능 | 상태 | 남은 일 |
| --- | --- | --- |
| `autonomous-workflow` | 사용 가능(지침 Skill, 코드 의존 없음) | 없음 |
| `orchestrator` | 이 Mac의 임시 `hard-cap` 설정으로만 작업자 시작 가능 | OV170-234(#537) 병합·시험판 설치, OV170-236 로컬 기본 위임 |
| overclock | 소스 저장소에서 거부 | OV170-235(#538) 병합·시험판 설치 |
| 작업 끝 자동 인계 | 없음 | OV170-239(긴 목록 진행 중 세션 교체 대비, 시작 전 필수는 아님) |

순서:

1. #537 → #538 → #540 병합(CI 통과 뒤)
2. OV170-236 → OV170-237 구현·병합(지휘 기본 위임을 로컬로)
3. 번호 시험판 공개 → 이 Mac 설치(백업 먼저) → `hive usage-guard set --mode auto --tool claude`로 되돌린 뒤 작업자 시작 확인 → `hive overclock on`
4. 인계 파일 작업 시작. OV170-238·239는 같은 지휘 안에서 병행
