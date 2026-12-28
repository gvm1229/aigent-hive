# Aigent Hive 활성 계획

> Revision: 545
> 기준일: 2026-12-28
> Product version: `0.17.0`
> 공개 Stable: `0.16.1`(2026-11-26 출시)
> 현재 단계: 0.17.0 구현과 번호 시험판
> 공개 시험: `0.17.0-test.38`(Windows PC 설치 완료, 맥은 `0.17.0-test.37`)
> 다음 공개 시험: `0.17.0-test.39`(결함 수정, `hive loop` 삭제, 마무리 알림) → 40번(믿고 맡기기) → 41번(최종 후보)
> 정식판 목표: 2027-01-02(한국 시각). 품질 우선, 승인은 별도
> 작업 브랜치: 작업마다 `develop`에서 생성(2026-12-11, [개발 작업 방식](../../.agents/directives/references/development-workflow.md))

## 목표와 결정

- [믿고 맡기기](../plans/active/0.17.0-trusted-workflow.md): 앱 기능 우선, 작업 방식 설정, 루프 삭제. 지킬 약속은 [목표 문서](../architecture/trusted-workflow.md)(2026-12-28 문구 승인)
- [자율 루프](../plans/active/0.17.0-autonomous-loop.md): 삭제한 루프의 기록과 이월 항목
- [하위 기능 역할 재배치](../plans/active/0.17.0-subfunctions-realign.md): Apollon(지식)⇄Demeter(글쓰기), 웹 디자인 담당 Aphrodite와 동봉 디자인 묶음
- [자율 진행·정리 Skill·브라우저](../plans/active/0.17.0-skills-browser.md): `autonomous-workflow`, `ai-slop-cleaner`, 브라우저 선택, 상류 원본 동기화
- [전역 업데이트로 프로젝트 맞추기](../plans/active/0.17.0-project-sync.md): 전역 Hive만 갱신하면 `.hive/`가 있는 프로젝트가 따라옴. Hive 없는 프로젝트는 영원히 수동
- [세션 작업 폴더](../plans/active/0.17.0-home-workspace.md): 사용자 폴더 세션은 묻지 않고 전용 작업 폴더 사용, 그 밖의 폴더는 작업 폴더 사용 여부를 한 번 질문
- [정식판 전 수정](../plans/active/0.17.0-prerelease-fixes.md): 이 PC 확인에서 나온 수정
- [업그레이드 계약 닫기](../plans/active/0.17.0-upgrade-closure.md): 옛 버전 무사고 갱신, Hive 자기 상태 격리, 계약 정본과 남은 증거
- [정식판 전 수정 2](../plans/active/0.17.0-prerelease-fixes-2.md): 지식 조회 실패, 넘기기 과잉 금지, npm 갱신 확인 실패
- [업데이트 경로 감사 결함](../plans/active/0.17.0-update-path-audit.md): 정적 감사(#407)에서 검증된 결함 24건, 1–9는 정식판 전 필수
- [갱신 실패 안내](../plans/active/0.17.0-update-help.md): 옛 버전 갱신 실패 때 CLI 도움 페이지 링크·Discord 공지, 갱신 행렬, 계획 밖 변경 등록
- [전역 지식 오염 방지·고정 규칙 전달](../plans/active/0.17.0-rule-scope.md): 프로젝트 이름이 든 전역 사실 차단, 고정 규칙을 요청마다 전달, 이전 결정을 뒤집기 전 질문
- [자율 루프 자동 재개와 이름 변경](../plans/active/0.17.0-loop-resume-rename.md): 삭제한 루프의 기록
- [orchestrator](../plans/active/0.17.0-orchestrator-skill.md): 지휘 세션이 작업자를 나눠 맡기는 Skill, [소스 Skill과 지침](../plans/active/0.17.0-orchestrator-source.md), [서명된 모델 표](../plans/active/0.17.0-model-table.md), [사용량 모니터 auto 방식](../plans/active/0.17.0-usage-auto.md).
- 시작 승인: 유지관리자 2026-11-28 "yes, I approve of the version 0.17.0". 행동 기준은 `autonomous-workflow`. 정식·main 통합·게시·PC 설치는 0.17.0에 대한 별도 명시 승인 필요
- 정식판 조건에서 제외(유지관리자 2026-12-26): `OV170-243`, `OV170-270`, `OV170-351`만. 이유: `main` 병합 뒤에만 확인 가능. 0.17.0 정식판 뒤에 완료, 대상 버전 `0.17.1`
- [실행 장소 규칙](../plans/overhaul/venue.md): 실제 호스트·PC 설치·자격 증명 단계는 local

## Completion index

- 완료·미완료 집계: 파일에 저장하지 않음(OV170-297). `python scripts/check-plan-state.py --summary`로 출력, 또는 [`develop` CI 실행](https://github.com/gvm1229/aigent-hive/actions/workflows/ci.yml?query=branch%3Adevelop+event%3Apush)의 요약 화면

## Active fragments

| Fragment | Checklist | 범위 |
| --- | --- | --- |
| [0.17.0-trusted-workflow.md](../plans/active/0.17.0-trusted-workflow.md) | `OV170-417,431–440` | 믿고 맡기기 |
| [0.17.0-autonomous-loop.md](../plans/active/0.17.0-autonomous-loop.md) | `OV170-001–014`·`OV170-024–027,053` | 자율 루프와 넘어온 항목 |
| [0.17.0-subfunctions-realign.md](../plans/active/0.17.0-subfunctions-realign.md) | `OV170-015–019,064,270` | 하위 기능 역할 재배치 |
| [0.17.0-skills-browser.md](../plans/active/0.17.0-skills-browser.md) | `OV170-020–023,367` | 자율 진행·정리 Skill·브라우저 |
| [0.17.0-project-sync.md](../plans/active/0.17.0-project-sync.md) | `OV170-029–033,036,052,375,389–390,402–403,405,407–409,412,415,441` | 전역 업데이트로 프로젝트 맞추기 |
| [0.17.0-same-project.md](../plans/active/0.17.0-same-project.md) | `OV170-411,428,454` | 여러 컴퓨터의 같은 프로젝트 |
| [0.17.0-home-workspace.md](../plans/active/0.17.0-home-workspace.md) | `OV170-046–051,319,396–397,414,421,423–425,444–447` | 세션 작업 폴더와 샌드박스 |
| [0.17.0-prerelease-fixes.md](../plans/active/0.17.0-prerelease-fixes.md) | `OV170-078–087,091–102,195,303–304,306,383,391–393` | 정식판 전 수정 |
| [0.17.0-upgrade-closure.md](../plans/active/0.17.0-upgrade-closure.md) | `OV170-088–090,299–300,313–314,323–325,328,330,336–338,340–341,344–346,349–350,352–353,360–361,363–364,374,378,420,422` | 업그레이드 계약 닫기 |
| [0.17.0-prerelease-fixes-2.md](../plans/active/0.17.0-prerelease-fixes-2.md) | `OV170-202–204,229–236,238–239,359` | 정식판 전 수정 2 |
| [0.17.0-update-path-audit.md](../plans/active/0.17.0-update-path-audit.md) | `OV170-205–228,241,305,307,362` | 업데이트 경로 감사 결함 |
| [0.17.0-update-help.md](../plans/active/0.17.0-update-help.md) | `OV170-103–105,110,113–117,248,252,260,351,354,357–358,376,394` | 갱신 실패 안내·계획 밖 작업 등록 |
| [0.17.0-rule-scope.md](../plans/active/0.17.0-rule-scope.md) | `OV170-106–108,242,426–427` | 전역 지식 오염 방지·고정 규칙 전달·질문 규칙 |
| [0.17.0-loop-resume-rename.md](../plans/active/0.17.0-loop-resume-rename.md) | `OV170-111–112,377,416,418` | 자율 루프 자동 재개와 이름 변경 |
| [0.17.0-orchestrator-source.md](../plans/active/0.17.0-orchestrator-source.md) | `OV170-150–152,182,233,237` | orchestrator 소스 Skill과 지침 |
| [0.17.0-orchestrator-skill.md](../plans/active/0.17.0-orchestrator-skill.md) | `OV170-153,157–159,161–164,174,183–184,187–188,191–194,197,244,247` | orchestrator 제품 Skill·자율 루프·출시 자격 |
| [0.17.0-orchestrator-rules.md](../plans/active/0.17.0-orchestrator-rules.md) | `OV170-292–293,311,317,327,333,339,343,365–366,369,370,386–387,395,398` | orchestrator 규칙 보완, 정식판 직전 검토의 1회용 허가 |
| [0.17.0-model-table.md](../plans/active/0.17.0-model-table.md) | `OV170-154–156,243` | 서명된 모델 표 |
| [0.17.0-usage-auto.md](../plans/active/0.17.0-usage-auto.md) | `OV170-165–173,175–181,185–186,240,245–246,249–251` | 사용량 모니터 auto 방식 |
| [0.17.0-usage-monitor.md](../plans/active/0.17.0-usage-monitor.md) | `OV170-254–258,329,332,334,335,368,371–373,380–382,384–385` | 사용량 모니터 전환 |
| [0.17.0-cloud-sync.md](../plans/active/0.17.0-cloud-sync.md) | `OV170-271–285` | 클라우드 지식 동기화 |
| [0.17.0-ci-speed.md](../plans/active/0.17.0-ci-speed.md) | `OV170-286–289,297,301,331,342,347–348,355–356,379,430,442–443` | CI 속도 |

## 이전 근거

- [재정비 순서](../plans/overhaul/README.md)·[정식 0.16.1 근거](../research/overhaul/OV161-007.md)·[정식 0.16.0 근거](../research/overhaul/OV160-011.md)·[단계 5 근거 색인](../research/overhaul/stage-5-closeout.md)
- [이전 활성 계획 색인](../archive/plans/0.16.1-closeout.md)·[0.17.0 완료 조각](../archive/plans/0.17.0-completed.md)·[보관 계획 근거](../research/overhaul/archived-plan-evidence.md)
