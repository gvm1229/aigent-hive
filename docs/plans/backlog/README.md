# 버전 미지정 후속 목록

> 검토일: 2026-11-10

현재 대기 항목과 활성 계획으로 옮기거나 종료한 후보의 색인. [2026-10-05 결정](../../decisions/ADR-0025-0.11.2-scope.md) 기준.

## 대기

- [0.12.0 미완료9개](0.12.0-deferred-host-acceptance.md): 사용자 승인으로 이번 안정판 범위 밖, 후속 버전 미지정·실제 증거 대기
- [운영체제별 미룬 확인](deferred-os-checks.md): 실제 해당 운영체제 컴퓨터가 필요한 확인 모음, 그 컴퓨터 사용 시 일괄 실행

| 항목 | 상태 | 재개 조건 |
| --- | --- | --- |
| [Claude 실제 호스트·사용량 검증](claude-host-acceptance.md) | 실제 실행 근거 대기 | 재정비 단계 2 `OVX-005`–`OVX-007`의 Claude Code 창 실행 근거와 미래 범위 편입 |
| [게시자 서명](platform-signing.md) | 외부 승인 대기 | 승인된 인증서·안전한 CI 서명 환경 |
| [미완료 감시 갱신 복구](monitor-upgrade-recovery.md) | Windows 재현 대기 | 격리 Windows 재현 또는 이 PC 갱신의 실패 단계 확인 |
| [소개 사이트 독립 배포](website-separate-repo.md) | 사이트 저장소 이전 진행 중 | 사이트 저장소 운영 배포 확인 뒤 `website/` 삭제·출시 확인 단계 추가 |
| 데스크톱 앱 사용자 화면([가능성 조사](../../facts/ko/hive-desktop-feasibility.md)) | 유지관리자 선호: CLI보다 완전한 데스크톱 앱, 범위 미지정 | 버전 계획 편입 결정 |

## 0.11.2 편입

| 원래 후보 | 현재 소유 |
| --- | --- |
| [주기 감시·자동 중단](periodic-usage-interruption.md) | HCT112-002·003 |
| [작업 자동 분담](host-work-delegation.md) | HCT112-004 |
| [Graphify 전체 지식 확장](graphify-knowledge-graph.md) | GPH112-001–003 |

## 종료·참고

| 항목 | 결정 |
| --- | --- |
| [Notion 정본](notion-wiki-backend.md) | 사용자 요청으로 폐기 |
| [벡터와 엔진 비교](alternative-indexes.md) | 구현 완료·종료, 비교 자료 참고 보존 |
| [Obsidian](obsidian-integration.md) | 기본 Markdown 사용 가능, 별도 플러그인 후보 종료 |

후속·종료 항목의 현재 완료율 합산 금지. 실행 기준은 [PLAN](../PLAN.md)의 등록 문서만 사용. [과거 기록](../../archive/README.md) 보존.
