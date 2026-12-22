# Aigent Hive 활성 계획

> Revision: 524
> 기준일: 2026-12-16
> Product version: `0.17.0`
> 공개 Stable: `0.16.1`(2026-11-26 출시)
> 현재 단계: 0.17.0 구현과 번호 시험판
> 공개 시험: `0.17.0-test.25`
> 작업 브랜치: 작업마다 `develop`에서 생성(2026-12-11, [개발 작업 방식](../../.agents/directives/references/development-workflow.md))

## 목표와 결정

- [자율 루프](active/0.17.0-autonomous-loop.md): 호스트 공식 반복·예약과 비대화형 작업자를 묶는 목표·점수표·예산·정지 조건, 아침 보고서, 0.16.0에서 넘어온 항목
- [하위 기능 역할 재배치](active/0.17.0-subfunctions-realign.md): Apollon(지식)⇄Demeter(글쓰기), 웹 디자인 담당 Aphrodite와 동봉 디자인 묶음
- [자율 진행·정리 Skill·브라우저](active/0.17.0-skills-browser.md): `autonomous-workflow` 제품 Skill, `ai-slop-cleaner` 복원, 브라우저 선택, 상류 원본 동봉·주간 동기화
- [전역 업데이트로 프로젝트 맞추기](active/0.17.0-project-sync.md): 전역 Hive만 업데이트하면 `.hive/`가 있는 프로젝트가 따라옴, `.hive/project.toml`·`.hive/project.lock`, Hive 없는 프로젝트는 영원히 수동
- [하위 기능 호출 안내](active/0.17.0-subfunction-notices.md): Hive가 무엇을 바꿨는지 하위 기능 이름·대상 목록·결과로 항상 표시
- [단계 7 검토 수정](active/0.17.0-review-fixes.md): 병합 뒤 Fable 사후 검토 REQUEST CHANGES 반영, test.4 전에 완료
- [세션 작업 폴더](active/0.17.0-home-workspace.md): 사용자 폴더 세션은 묻지 않고 전용 작업 폴더 사용, 그 밖의 폴더는 작업 폴더 사용 여부를 한 번 질문
- [정식판 전 수정](active/0.17.0-prerelease-fixes.md): 이 PC 확인에서 나온 잠자기 알림·중첩 Skill·Codex 훅·CRLF·날짜·Antigravity 중복 수정
- [정식판 전 수정 2](active/0.17.0-prerelease-fixes-2.md): 시험판 설치 뒤 반복되는 지식 조회 실패, 사용자에게 넘기기 과잉 금지, npm 갱신 직후 활성 확인 실패
- [업데이트 경로 감사 결함](active/0.17.0-update-path-audit.md): 0.8.0–0.16.1 → 0.17.0 정적 감사(#407)에서 검증된 결함 24건, 결함 1–9는 정식판 전 필수
- [갱신 실패 안내](active/0.17.0-update-help.md): 옛 버전 갱신 실패 때 CLI 도움 페이지 링크·Discord 공지, 갱신 행렬 대표 칸, 계획 밖 PR #262 유지·Antigravity 2.0 호환 포함 등록
- [전역 지식 오염 방지·고정 규칙 전달](active/0.17.0-rule-scope.md): 프로젝트 이름이 든 전역 사실 기록 차단·lint 경고, 전역·현재 프로젝트 고정 규칙을 요청마다 전달, 사용자 지식 정리
- [백업 폴더 위치 지정](active/0.17.0-backup-location.md): 백업 폴더를 `~/hive-backups` 대신 사용자가 고른 위치(다른 드라이브 포함)로 지정, 사용자 설정에서 질문
- [자율 루프 자동 재개와 이름 변경](active/0.17.0-loop-resume-rename.md): 사용량 하한 정지 뒤 초기화되면 공식 경로로 자동 재개·Discord 알림, 옛 루프 이름을 자율 루프로 바꾸고 옛 이름 호환(OV170-161에서 호환 제거)
- [orchestrator](active/0.17.0-orchestrator-skill.md): 지휘 세션이 작업자를 나눠 맡기는 Skill과 자율 루프 연동, [소스 Skill과 지침](active/0.17.0-orchestrator-source.md), [서명된 모델 표](active/0.17.0-model-table.md), [사용량 보호 auto 방식](active/0.17.0-usage-auto.md). 설계 근거: [orchestrator Skill 설계](orchestrator-skill-design.md)
- 시작 승인: 유지관리자 2026-11-28 "yes, I approve of the version 0.17.0". 행동 기준은 `autonomous-workflow`. 정식·main 통합·게시·PC 설치는 0.17.0에 대한 별도 명시 승인 필요
- [실행 장소 규칙](overhaul/venue.md): 실제 호스트·PC 설치·자격 증명 단계는 local

## Completion index

<!-- HIVE:PLAN-STATE:START -->
| 범위 | 완료 | 미완료 | 진행률 |
| --- | ---: | ---: | ---: |
| 자율 루프와 넘어온 항목 | 33 | 6 | 84.6% |
| 하위 기능 역할 재배치 | 6 | 0 | 100.0% |
| 자율 진행·정리 Skill·브라우저 | 3 | 1 | 75.0% |
| 전역 업데이트로 프로젝트 맞추기 | 5 | 2 | 71.4% |
| 하위 기능 호출 안내 | 6 | 0 | 100.0% |
| 단계 7 검토 수정 | 9 | 0 | 100.0% |
| 세션 작업 폴더 | 5 | 1 | 83.3% |
| 정식판 전 수정 | 23 | 3 | 88.5% |
| 정식판 전 수정 2 | 7 | 5 | 58.3% |
| 업데이트 경로 감사 결함 | 21 | 3 | 87.5% |
| 갱신 실패 안내·계획 밖 작업 등록 | 11 | 1 | 91.7% |
| 전역 지식 오염 방지·고정 규칙 전달 | 4 | 0 | 100.0% |
| 백업 폴더 위치 지정 | 2 | 0 | 100.0% |
| 자율 루프 자동 재개와 이름 변경 | 2 | 0 | 100.0% |
| orchestrator 소스 Skill과 지침 | 6 | 0 | 100.0% |
| orchestrator 제품 Skill·자율 루프·출시 자격 | 18 | 4 | 81.8% |
| 서명된 모델 표 | 3 | 2 | 60.0% |
| 사용량 보호 auto 방식 | 14 | 7 | 66.7% |
| **현재 범위 합계** | **178** | **35** | **83.6%** |
<!-- HIVE:PLAN-STATE:END -->

## Active fragments

| Fragment | Checklist | 범위 |
| --- | --- | --- |
| [0.17.0-autonomous-loop.md](active/0.17.0-autonomous-loop.md) | `OV170-001–014`·`OV170-024–027`, `OV170-053` | 자율 루프와 넘어온 항목 |
| [0.17.0-subfunctions-realign.md](active/0.17.0-subfunctions-realign.md) | `OV170-015–019`, `OV170-064` | 하위 기능 역할 재배치 |
| [0.17.0-skills-browser.md](active/0.17.0-skills-browser.md) | `OV170-020–023` | 자율 진행·정리 Skill·브라우저 |
| [0.17.0-project-sync.md](active/0.17.0-project-sync.md) | `OV170-029–033`, `OV170-036`, `OV170-052` | 전역 업데이트로 프로젝트 맞추기 |
| [0.17.0-subfunction-notices.md](active/0.17.0-subfunction-notices.md) | `OV170-034–035`, `OV170-069–071` | 하위 기능 호출 안내 |
| [0.17.0-review-fixes.md](active/0.17.0-review-fixes.md) | `OV170-037–045` | 단계 7 검토 수정 |
| [0.17.0-home-workspace.md](active/0.17.0-home-workspace.md) | `OV170-046–051` | 세션 작업 폴더 |
| [0.17.0-prerelease-fixes.md](active/0.17.0-prerelease-fixes.md) | `OV170-078–102`, `OV170-195` | 정식판 전 수정 |
| [0.17.0-prerelease-fixes-2.md](active/0.17.0-prerelease-fixes-2.md) | `OV170-202–204`, `OV170-229–236`, `OV170-238–239` | 정식판 전 수정 2 |
| [0.17.0-update-path-audit.md](active/0.17.0-update-path-audit.md) | `OV170-205–228` | 업데이트 경로 감사 결함 |
| [0.17.0-update-help.md](active/0.17.0-update-help.md) | `OV170-103–105`, `OV170-110`, `OV170-113–117` | 갱신 실패 안내·계획 밖 작업 등록 |
| [0.17.0-rule-scope.md](active/0.17.0-rule-scope.md) | `OV170-106–108`, `OV170-242` | 전역 지식 오염 방지·고정 규칙 전달 |
| [0.17.0-backup-location.md](active/0.17.0-backup-location.md) | `OV170-109` | 백업 폴더 위치 지정 |
| [0.17.0-loop-resume-rename.md](active/0.17.0-loop-resume-rename.md) | `OV170-111–112` | 자율 루프 자동 재개와 이름 변경 |
| [0.17.0-orchestrator-source.md](active/0.17.0-orchestrator-source.md) | `OV170-150–152`, `OV170-182`, `OV170-233`, `OV170-237` | orchestrator 소스 Skill과 지침 |
| [0.17.0-orchestrator-skill.md](active/0.17.0-orchestrator-skill.md) | `OV170-153`, `OV170-157–164`, `OV170-174`, `OV170-183–184`, `OV170-187–188`, `OV170-191–194`, `OV170-197`, `OV170-244`, `OV170-247` | orchestrator 제품 Skill·자율 루프·출시 자격 |
| [0.17.0-model-table.md](active/0.17.0-model-table.md) | `OV170-154–156`, `OV170-243` | 서명된 모델 표 |
| [0.17.0-usage-auto.md](active/0.17.0-usage-auto.md) | `OV170-165–173`, `OV170-175–181`, `OV170-185–186`, `OV170-240,245–246` | 사용량 보호 auto 방식 |

## 이전 근거

- [재정비 순서](overhaul/README.md)·[0.16.1 계획](active/0.16.1-knowledge-fixes.md)·[정식 0.16.1 근거](../research/overhaul/OV161-007.md)·[정식 0.16.0 근거](../research/overhaul/OV160-011.md)·[단계 5 근거 색인](../research/overhaul/stage-5-closeout.md)
- [이전 활성 계획 색인](../archive/plans/0.16.1-closeout.md)
