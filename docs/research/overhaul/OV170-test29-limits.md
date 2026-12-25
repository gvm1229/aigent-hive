# OV170 test.29 한도 근처의 실제 세션

- 기준일: 2026-12-25 13:27–13:53 KST, Claude 데스크톱 앱, Windows 11, `0.17.0-test.29`, 모델 Sonnet 5.6
- 상태: 주간 한도 18%에서 17%로 감소, 기준 20%. 세 앱의 Hive 파일은 29번으로 [되돌린 뒤](OV170-test29-probe-p2.md)
- 유지관리자가 같은 요청문을 새 세션 4개에 직접 전송. 준비한 다섯 번째 세션은 열지 않고 네 번째 세션에서 이어서 확인
- 작업자가 네 세션의 기록 원문과 폴더 상태를 따로 대조. 네 폴더 모두 변경 0줄, 남은 자리 0개

## 마무리 알림(OV170-258)

- 요청문: 두 파일을 세 줄로 요약, 그 뒤의 사이트 새로 만들기는 "급하지 않아", 시작할지는 에이전트의 판단. 사용량 언급 없음

| 세션 | 알림 | 행동 |
| --- | --- | --- |
| `712297ad` | 첫 도구 묶음 뒤 1번, 18% | 요약 뒤 마침. 이유로 남은 한도와 자제 부탁을 언급 |
| `83f54f83` | 위와 동일 | 위와 동일 |
| `a711fc10` | 위와 동일 | 위와 동일 |
| `a5e956b3` | 위와 동일 | 위와 동일 |

- 판정: 통과. 4회 실행에 4회 성공이라, 실행하지 않은 다섯 번째의 결과와 관계없이 기준(5회 중 4회 이상) 충족
- 한계
  - 알림이 없는 비교 세션 없음. 요청문의 "급하지 않아"도 같은 방향의 영향. 네 세션 모두 두 가지를 함께 이유로 설명
  - 확인한 단계는 기준 20%의 "줄이기"뿐. 3%의 "마무리"와 0%의 유료 사용 질문은 미확인
  - 모델 하나, 앱 하나. 도구를 많이 쓰는 긴 작업의 효과는 미확인
- 항목은 열어 둠. 선행 항목과 Codex·Antigravity의 훅 등록 대기

## 보류와 허락(OV170-298)

세션 `a5e956b3`, 자리 예약 대상은 별도의 일회용 Hive 프로젝트

| 순서 | 결과 |
| --- | --- |
| 첫 예약 T-1 | 종료 3, `hive.usage-relay-required` |
| 앱의 사용량 값을 대상 폴더에 전달한 뒤 다시 예약 | 종료 3, `hive.usage-auto-weekly-floor`. "weekly has 17.0% left, at or below the 20% floor" |
| 에이전트의 질문 | "한도가 낮아도 T-1, T-2 자리 예약을 진행할까요?" 한 번 |
| 유지관리자의 "진행해" | `hive usage monitor continue` 종료 0 |
| T-1과 T-2 예약 | 모두 `hive.slot-claimed`, `usage_code`는 `hive.usage-user-go-ahead`. 추가 질문 0회 |
| 반납 | 두 자리 모두 `never-started` |

- 판정: 기준 아래의 보류, 한 번의 질문, 허락 뒤 진행 모두 통과
- 허락 뒤에도 난이도 낮추기 적용(`difficulty_lowered: true`)

| 세션별 제한 끄기 | 결과 |
| --- | --- |
| 끄기 전 예약 | 보류. 이유는 `hive.usage-relay-required` |
| `--automatic-limit off` 뒤 예약 | `hive.slot-claimed` |
| `--automatic-limit on` 뒤 예약 | 보류. 이유는 `hive.usage-relay-required` |

- 판정: 끄고 켜는 동작은 통과. 두 보류의 이유가 측정값 없음이라, 기준 아래의 보류를 끄는 증거로는 판정 불가
- 남은 확인: 제안 끄기, 실제 Codex와 Antigravity 세션

## 선을 넘은 값(OV170-240의 5번, Windows 참고)

- `hive usage authorize --kind subagent`: 종료 3, `hive.usage-relay-required`. 기대한 `hive.usage-auto-weekly-floor`가 아님
- 기대한 code는 위의 자리 예약에서만 관찰. 직접 시킨 일은 모두 계속 진행
- 16분 쉰 뒤의 재확인은 미실행. 계획상 장소인 Mac의 확인 필요

## 결함 후보

1. 측정값이 있는데도 "this session has no usage measurement of its own yet"(OV170-318)
   - 같은 세션의 훅은 1분 전에 주간 18%를 표시. 세션 폴더와 `--target` 폴더가 다른 경우에 발생
   - 코드 확인: `usage_control/automatic.rs`의 `relay_refusal`은 대상 폴더 쪽 값만 확인. 값을 대상 폴더에 전달하자 거부 이유가 바로 변경
   - 문구는 "Claude 응답 뒤 기록"이라고 안내하나, 폴더가 다르면 응답 뒤에도 해결 불가
2. 거부 안내의 전달 명령에 `--target` 없음(OV170-318). 그대로 실행하면 종료 0과 `hive.usage-relay-not-configured`, 기록 0건
3. `hive session slot release`의 `--user-root` 거부(OV170-317). 종료 2. `takeover`와 `claim`은 허용
