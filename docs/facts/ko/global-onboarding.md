---
schema_version: 1
pair_id: global-onboarding
topic_slug: global-onboarding
language: ko
counterpart: ../en/global-onboarding.md
title: "전역 설정"
summary: "신규0.14.0 자동 중단 비활성과 기존 선택 재검토, 사용자 자료 보존"
tags: [bootstrap, onboarding, setup]
aliases: ["User setup"]
sources:
  - "repo:README.md#sha256:dc2c1e084950d1e629f2b29474c27db397fcc8cb98819c2b62a4de3469353583"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:apply_planned_user_projection#sha256:470e666895b1a9747fb9e6a997201116ea905675ccafaa77dc2fa8e59373be0f"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:authenticated_retired_user_skill_files#sha256:73e11f0bfdea3031509a087ecf9564bbda0a0ebe4e2f3913473e6c2086a692f3"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:describe_result#sha256:38e0f5104cf9ed34e183d448767f078595875c191ad029bbf5431e0a93bdf902"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:plan_user_projection#sha256:9706412bf993d844e040e6e26f1f60afc63a26a00637a42148be86034d2c33e8"
  - "repo:crates/hive-core/src/preferences.rs#sha256:adc3011d646b49d7bea956a3d5be720cf10ffbaad9feb7024fa16acf062556d7"
  - "repo:docs/archive/plans/foundations/native-usage-sensor.md#sha256:231e96967c32029d539eb82f245399e37156a43c2028be8a01a51215a5455807"
  - "repo:docs/archive/plans/foundations/usage-guard-policy.md#sha256:4b99d1f046ff56eeb9102b99dec4e88226ca2cdfa4947bb233c9a5c541a19172"
  - "repo:docs/archive/plans/foundations/user-onboarding-shared-index.md#sha256:2253508f42511c793d5e96739eb3316d149e8112736926e6c04199232cf7326a"
  - "repo:docs/archive/plans/foundations/windows-global-setup-hardening.md#sha256:422649ef3ca475aca9e3a86a2ddd2bbbb3895221d7bc39fe4417010664dee47f"
  - "repo:docs/decisions/ADR-0012-global-onboarding-shared-index.md#sha256:dea6123b7b193eb760a37b198566f9318d868fd7035491ac10756de0d4315530"
  - "repo:docs/decisions/product-release-decisions.md#sha256:3620f38dc575abdd65508175d3a33b7e998b957d70b05c8c807337eafa5a0321"
  - "repo:harness/skills/user-setup/SKILL.md#sha256:4ab2027757f52985fc76e55bb49378f6fe1160872a87c76398a4db737f3276f9"
  - "repo:harness/user-setup/catalog.yml#sha256:4df5019bdfc22b0356c72820cfb1665a920e7459cec65e9ca9f6b3df192ef60d"
  - "repo:schemas/user-setup.schema.json#sha256:222c25d17bc6e0333e43f72ab7a107b059b8ef0f004516a3a0ed62892e3e994f"
links: [project-onboarding, test-distribution, usage-guard-thresholds]
reviewed_revision: "git:2c804e7809832adcdd9cba8ec1cfd8f4e0bffb6e"
status: active
---

# 전역 설정

- 0.14.0 이전: 빠른 설정의 보호 활성화·남은 사용량20% 권장, 맞춤 설정의 한도 질문
- 신규0.14.0: 자동 중단 비활성. 기존 선택·출처 불명의 CLI 재검토, 비대화형 갱신의 선택 보존
- 기본 조회 실패 확인과 별도 동의 전 CodexBar 비노출
- 설정·갱신·제거의 현재 Skill 구성 유지, 인증된 폐기 빈 폴더 정리, 지식·선호·외부 바이트 보존

- 이미 받은 선택은 CLI의 `answer_patch_template`에서 형식·판 번호를 유지하고 answers에만 입력, 파일 경로를 `--answers`로 전달. 사용자 값을 추측하거나 표제에서 키를 만들어 넣지 않는 계약
