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
  - "repo:docs/guides/test-lanes.md#sha256:459cd3c705c268e10ad297f662d6644a886cf511b07871b9d468f8b2a2a92f91"
  - "repo:scripts/test-lanes.py#sha256:dbef46f0b112f3b773cce76786ba07ccc4b8ec0bd27f6440774eb6abaf3a34a2"
  - "repo:scripts/test_artifacts.py#sha256:07b6644f90e9133eb624eb7089a287bd2a1e41faffbb695105ee2c1cfcb857a7"
  - "repo:tests/conformance/contracts/test_run_role_contracts.py#sha256:f9eac25428b7ea5843deca04746f91f7c69af871f757e6a7d208457c34998a6f"
  - "repo:tests/conformance/integration/test_connected_setup_lifecycle.py#sha256:8ca44465aa3fbcc6e1d6faa0494fb6241bfc98f224712c441757c6494dc6739f"
  - "repo:tests/conformance/lanes.toml#sha256:b3847cdece50114f72af004e1fdced1523965db1a9d2ec62e76473a05b7c4290"
links: [release-verification, test-fault-isolation]
reviewed_revision: "git:2c804e7809832adcdd9cba8ec1cfd8f4e0bffb6e"
status: active
---

# 시험 lane 대장

- 목적별 Python package·tests/conformance/lanes.toml에 재귀 test_*.py 전부 배정: documentation/security/contract/integration/release
- 누락·중복 거절, 변경 경로 선택·JSON 시간 기록, 안정성·과거 갱신 시험/자료 보존
- `--shard K/N`: 모듈마다 한 조각, `--jobs N`: 작업 안 동시 실행. CI가 조각의 합과 대장 전체의 일치 확인
- daily: 기존 Git 근거·정확 경로 검토, 미검토·만료·중복 제외20GiB 초과 점검
- CARGO_INCREMENTAL=0 기본·명시 설정 보존, 실행 중·연결·변경 파일 삭제 거절
- 지문v2: 폴더 크기만 제외·이름/유형/시각/신원/파일 크기 유지, 구형은 재검토
- deps/build/incremental별 검토로 동결 파일 제자리 보존
- 정리의 tests/ 새 문서·커밋 금지, 감사 기록 .agents/work/test-artifacts/cleanup/, 기존 Git 근거 유지
