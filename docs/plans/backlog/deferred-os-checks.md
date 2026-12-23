# 운영체제별 미룬 확인

> 검토일: 2026-12-23

실제 컴퓨터가 필요한 확인은 GitHub 이슈로만 관리. 이 문서에 새 항목 추가 금지.

| 꼬리표 | 실행하는 곳 |
| --- | --- |
| [`local-windows`](https://github.com/gvm1229/aigent-hive/issues?q=is%3Aopen+label%3Alocal-windows) | 유지관리자의 윈도우 PC |
| [`local-mac`](https://github.com/gvm1229/aigent-hive/issues?q=is%3Aopen+label%3Alocal-mac) | 유지관리자의 맥. 유지관리자가 직접 연 세션에서만 실행 |

- 그 컴퓨터를 쓸 수 있을 때 열린 이슈를 한 번에 실행하고 결과를 이슈에 기록. 규칙: [로컬 검사 지침](../../../.agents/directives/references/local-ci.md)
- 마지막 항목 `OV170-233`의 윈도우 확인은 2026-12-23 통과: 훅 설치 뒤 다른 작성자의 커밋 거부(종료 코드 1, 새 커밋 없음)
