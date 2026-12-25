# ADR-0030: overclock 방식은 숫자 상한만 잠시 해제

- 상태: accepted
- 날짜: 2026-12-21
- 범위: 0.17.0 OV170-197
- 근거: 유지관리자 결정(2026-12-17), [overclock 방식 설계](../plans/overclock-mode-design.md), [0.17.0 orchestrator 계획](../plans/active/0.17.0-orchestrator-skill.md)의 OV170-197
- 관련: [ADR-0028](ADR-0028-orchestrator-boundary.md), [ADR-0029](ADR-0029-disk-floor.md)(디스크 기준 `disk-floor`)

## 배경

- 작업자 수 상한(설정값, 기본 3)은 평소의 안전한 기본값. 급한 일에서 사용자가 손으로 "작업자 제한 없음"을 지시하던 방식은 끝나는 시점과 기록이 없음
- 상한을 푸는 동안에도 사용량 보호와 디스크 보호는 그대로 지켜야 함

## 결정

- 유지관리자 결정 4건(2026-12-17)
  1. overclock = orchestrator 작업자 수를 잠시 제한 없음으로. OV170-187의 상한 해제
  2. 모양: `hive`의 CLI 스위치 `hive overclock on [--for <기간>] [--task <ID>]`·`off`·`status`(구현에서 `renew` 추가)와 그것을 부르는 작은 `overclock` Skill. 자리 예약마다 스위치를 다시 읽고, 끝났으면 상한을 넘는 예약 거부
  3. 끝나는 조건(하나라도): 작업·목표 완료, 사용자의 끄기, 디스크 여유 공간 10% 미만(ADR-0029), 사용량 보호 정지, 시간 제한(기본 4시간, 최대 24시간), 지휘 세션의 임대 갱신 중단. overclock이 사용량 보호와 디스크 기준을 넘는 경우 없음
  4. 위험 기능: 시작마다 끝나는 조건을 알리고, 시작·끝과 이유를 기록
- 풀리는 것: 숫자 상한(설정 상한, `auto`의 속도 조절 자리 수, `max_slots`, 상수 3, `hard-cap`의 고정 3, 전달 측정 `relayed_max_slots`)뿐. 측정 신뢰 상한(길이 미상 `unknown_pace_slots`, 구조적 예외 상한)과 모델 상한은 유지
- 변경(유지관리자 결정 2026-12-22, OV170-244): 전달 측정 `relayed_max_slots`를 유지에서 해제로. 이유: Claude 데스크톱 앱에는 전달 측정뿐이라 overclock을 켜도 작업자 2명. 평소 기본값도 2에서 3으로 변경(허용 값 1–3). 예약마다 120초 안의 새 전달 값은 그대로 필수
- 변경(유지관리자 결정 2026-12-23·24, OV170-329): 사용량을 모른다는 이유의 행동 금지. 측정값이 없어도 예약 성공, 사용량을 모를 때의 작업자 수 상한과 모델별 상한 삭제. 120초 안의 전달 값 요구도 삭제. 측정된 모델 한도의 거부는 사용자가 진행하라고 하면 해제
- 임대 30분, 갱신 간격 10분 이하. 이유: OV170-196의 깨우기 규칙이 CI를 기다리는 세션에 길게는 20분 간격의 대비 깨우기를 둠. 한 번 깨어날 시간 20분에 여유 10분. 10분 간격은 한 번 놓쳐도 끊기지 않게 하는 여유
- 임대 자동 갱신: 같은 세대의 `hive session slot` 명령(`status`·`takeover` 제외) 성공 때. 갱신 범위는 시간 제한까지
- 상태 위치: 주 checkout의 `.hive/runtime/orchestrator/overclock.json`(없음 = 꺼짐)과 `overclock-history/`. 모든 worktree가 같은 스위치 공유
- 에이전트가 스스로 켜는 경로 없음. `overclock` Skill은 `allow_implicit_invocation: false`이고 orchestrator Skill은 `hive overclock on` 실행 금지

## 구현에서 정한 것(PR #485)

- `on`·`status`의 사용량 판정은 현재 세대 소유자로 자동 실행 허가 검사를 permit 발급 없이 수행. `authorize_automatic_dispatch`를 판정과 발급으로 나눔(동작 동일)
- 사용량 정지는 실제 검사가 도는 `claim`과 `on`에서만 끝 조건. `status`·`renew`·자리 명령 뒤 평가에서는 제외. 이유: 데스크톱 앱에서 120초 지난 전달 값만으로 overclock이 꺼지는 것 방지
- 프로젝트 투영의 명시 호출 예외: `hive-projection`의 `EXPLICIT_ONLY_SKILLS`와 `scripts/sync-user-plugin.py`에 `overclock`. 이유: 투영이 모든 Skill을 암시 호출로 바꾸면 위 "에이전트 자체 실행 금지" 보장 상실
- `hive loop` 새 반복 때의 평가는 없음. 루프 ID의 작업 완료는 다음 자리 명령이나 `status`에서 발견

## 결과

- 끝나도 실행 중 작업자는 계속 진행. 새 작업자 추가만 중단(ADR-0029와 같은 원칙)
- 상주 프로세스 없음. `on`·`status`·`renew`와 모든 `hive session slot` 명령이 끝 조건 평가
