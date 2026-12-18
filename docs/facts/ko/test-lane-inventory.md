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
  - "repo:docs/guides/test-lanes.md#sha256:ac5e2863835c6c3605986ff71600d6b6a626676dc745a781cc2d0e18a28fa451"
  - "repo:scripts/test-lanes.py#sha256:fc946a3f8b35cbd78c84712e581218812c5d5b9287a876f39ac43edda777abed"
  - "repo:scripts/test_artifacts.py#sha256:a44432d55f9835b276b04f961c31c5adac1a44cc696bc52118e8a774b0d6ec5f"
  - "repo:tests/conformance/contracts/test_run_role_contracts.py#sha256:76b3ca6dea80f0da390d90e4c0a3e26daac0f4026d1ba56409b6397b002e78cb"
  - "repo:tests/conformance/integration/test_connected_setup_lifecycle.py#sha256:8d12b9bdf2b19806fc6a492b87b89ac1ba956ca20c2fd1ec368752ae5600c823"
  - "repo:tests/conformance/lanes.toml#sha256:0cfbeeb0ac158012ffb0f0aae486ef0da708ecf4cf43385a2236fc0d6947ba3c"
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
