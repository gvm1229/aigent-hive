# Architecture 안내

현재 동작 구조와 trust boundary의 정본.

| 문서 | 범위 |
| --- | --- |
| [Source layout](source-layout.md) | Source·release·consumer tree와 crate ownership |
| [한국어 언어 core](korean-language-core.md) | 자동 한국어 검사·윤문·pack lifecycle |
| [선택형 벡터 검색](vector-search.md) | 동의·권한·파생 색인·중단 재개 계약 |
| [Role lifecycle](role-lifecycle.md) | Persistent role identity·handoff |
| [Run lifecycle](run-lifecycle.md) | Criterion·checkpoint·event·scheduler·receipt·cancel·resume |
| [Skill consent](skill-consent.md) | Optional Skill approval·activation |
| [Hook consent](hook-consent.md) | Fallback hook preview·consent·inert state |
| [Judge trust boundary](judge-trust-boundary.md) | Clean-context package·Ed25519 quorum |
| [Release·update trust boundary](release-update-trust-boundary.md) | Attestation·local integrity·migration·recovery |
| [갱신 행렬](update-matrix.md) | 옛 정식판 25개 → 후보 갱신 출시 관문, npm 메타데이터 관문 |
| [믿고 맡기기](trusted-workflow.md) | 앱이 바뀌어도 지킬 작업 방식의 약속·확인·앱별 부품 |
| [업그레이드 계약](upgrade-contract.md) | 어떤 옛 버전에서도 갱신 한 번(U1–U9)·강제 수단 |

관련 결정: [Decision 안내](../decisions/README.md).
