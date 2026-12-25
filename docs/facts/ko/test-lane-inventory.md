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
  - "repo:docs/guides/test-lanes.md#sha256:7d1cf93a46e04a90eb1942478ceaf75657ccfad3d7f1b5187590281ed38e2c7d"
  - "repo:scripts/test-lanes.py#sha256:2509e725fa33c767162001511d61dc265be83cf368ea41c5998b13967fe30487"
  - "repo:scripts/test_artifacts.py#sha256:eb95805e2b70fb5e31c57bbaac9e9df351bc36c8fca93591f2eb404c6b40fd5f"
  - "repo:tests/conformance/contracts/test_run_role_contracts.py#sha256:3cc11ba23684e14256005df8a189fa8c4e02653c7678c8d7c45716eecf9a9fd5"
  - "repo:tests/conformance/integration/test_connected_setup_lifecycle.py#sha256:fe34441657e6542b4c515261c9b87e1985e62043cefd7ee47abd698b97587f59"
  - "repo:tests/conformance/lanes.toml#sha256:221d053bfdb282e957c35c8c940d7fdeab842577930eddc80d5417417b1f13be"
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
