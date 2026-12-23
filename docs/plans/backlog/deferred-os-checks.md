# 운영체제별 미룬 확인

> 검토일: 2026-12-21

- 실제 해당 운영체제 컴퓨터 없이 자동화할 수 없는 확인만 기록. 규칙: [개발 작업 방식](../../../.agents/directives/references/development-workflow.md#where-work-runs)
- 그 운영체제 컴퓨터를 쓸 수 있을 때 해당 절의 항목 전체를 한 번에 실행
- 실행 뒤 결과를 원래 항목 계획에 기록하고 이 목록에서 해당 줄 삭제

## Windows

| 항목 | PR | 확인 내용 | 완료 기준 |
| --- | --- | --- | --- |
| `OV170-233` | [#540](https://github.com/gvm1229/aigent-hive/pull/540) | Windows 클론에서 `python3 scripts/branch-policy.py install-hooks --apply --set-identity` 실행 | 잘못된 이메일 커밋의 거부 확인 |

## macOS

없음

## Linux

없음
