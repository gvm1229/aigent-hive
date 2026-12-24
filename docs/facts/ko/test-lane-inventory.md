---
schema_version: 1
pair_id: test-lane-inventory
topic_slug: test-lane-inventory
language: ko
counterpart: ../en/test-lane-inventory.md
title: "시험 lane 대장"
summary: "목적별 시험 package와 단일 실행 lane 대장의 안정성 회귀 보존."
tags: [release, test, verification]
aliases: ["conformance lanes", "test inventory"]
sources:
  - "repo:docs/guides/test-cleanup.md#sha256:ff6a2ce93c809bf773968f020f432235b43e0ee07a0251a78708839fe3332272"
  - "repo:docs/guides/test-lanes.md#sha256:1cd780555c226688428fe0d4751fc0a284be8cc647e502366eb4b05cc15ed70e"
  - "repo:scripts/test-lanes.py#sha256:aaa70efc37c7cbf75c031c0f9d115ba9e871b4eea2f0106c52e3f817f087d704"
  - "repo:scripts/test_artifacts.py#sha256:07b6644f90e9133eb624eb7089a287bd2a1e41faffbb695105ee2c1cfcb857a7"
  - "repo:tests/conformance/contracts/test_run_role_contracts.py#sha256:0cf2f7768f224894d89eae752c7f8306c96768ec3aa1248d671752b35128c311"
  - "repo:tests/conformance/integration/test_connected_setup_lifecycle.py#sha256:fe34441657e6542b4c515261c9b87e1985e62043cefd7ee47abd698b97587f59"
  - "repo:tests/conformance/lanes.toml#sha256:cd0b5ddf2d81214315fc5f2ecadde2c626b2c8c016ba88278535b5fbe825073a"
links: [release-verification, test-fault-isolation]
reviewed_revision: "git:2c804e7809832adcdd9cba8ec1cfd8f4e0bffb6e"
status: active
---

# 시험 lane 대장

- 목적별 Python package·tests/conformance/lanes.toml에 재귀 test_*.py 전부 배정: documentation/security/contract/integration/release
- 누락·중복 거절, 변경 경로 선택·JSON 시간 기록, 안정성·과거 갱신 시험/자료 보존
- daily: 기존 Git 근거·정확 경로 검토, 미검토·만료·중복 제외20GiB 초과 점검
- CARGO_INCREMENTAL=0 기본·명시 설정 보존, 실행 중·연결·변경 파일 삭제 거절
- 지문v2: 폴더 크기만 제외·이름/유형/시각/신원/파일 크기 유지, 구형은 재검토
- deps/build/incremental별 검토로 동결 파일 제자리 보존
- 정리의 tests/ 새 문서·커밋 금지, 감사 기록 .agents/work/test-artifacts/cleanup/, 기존 Git 근거 유지
