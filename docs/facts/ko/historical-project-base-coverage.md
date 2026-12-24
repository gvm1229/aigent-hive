---
schema_version: 1
pair_id: historical-project-base-coverage
topic_slug: historical-project-base-coverage
language: ko
counterpart: ../en/historical-project-base-coverage.md
title: "과거 프로젝트 기준본 수용 범위"
summary: "선언된 프로젝트 갱신 source range와 exact full 기준본·matrix 수용의 대응"
tags: [migration, project-upgrade, regression, release]
aliases: ["과거 기준본 정합성"]
sources:
  - "repo:crates/hive-cli/src/project_upgrade.rs#fn:authenticate_full_historical_base#sha256:5c1f667a4bdd8e09f3c1723448356ff2223ad525c934fff7d1baf5736ee06046"
  - "repo:crates/hive-cli/src/project_upgrade.rs#fn:authenticate_historical_base#sha256:f862afeb71965129d43dce64e232d528ab8182b0e84992675dbaa9bbdd515fa0"
  - "repo:crates/hive-cli/src/project_upgrade.rs#fn:render_override_ledger#sha256:174a52fcec6ce9c1427219913d93acada22a950b2c1fe8bf567bd1b1c17fe715"
  - "repo:crates/hive-cli/tests/historical_project_upgrade.rs#sha256:ca41b70d5bf0830f6527361642439df6fd00a7ae9ebb10373afe28c934f17837"
  - "repo:crates/hive-render/src/lib.rs#fn:frozen_project_base_0_8_or_0_9#sha256:8129a22287a7f87eba344bca5985d6e26e94f6f15d9a25396695d0a06617bddd"
  - "repo:crates/hive-render/src/lib.rs#fn:historical_project_upgrade_candidate_in#sha256:9097888b561211ab262d470a8d437b9e1f22b46ac0c89dabf542c4fc77133323"
  - "repo:crates/hive-render/src/lib.rs#fn:requires_full_historical_project_base#sha256:cf5ea83a2a4e060cbc21da4aa7615940a0828e9c588511f157bff8921777a278"
  - "repo:docs/archive/plans/releases/0.9.5/release-0.9.5-stable-publication.md#sha256:70ed823701fa0ae8be728d97b8705846f0eaa50e6e8758425d439bfee4d1334c"
  - "repo:scripts/accept-public-hive.py#sha256:3dee15eea5f5f82f69de233c8190a7da747204ae762e27d4e8f3c6ef1d48f42d"
  - "repo:scripts/check-project-base-coverage.py#sha256:8a7367a4eb3fefaa7ddea3089c890855a86ff919e71674b8ca66bafcf20bdc4e"
  - "repo:scripts/qualify-project-predecessors.py#sha256:9ff5cf033f79688723505cef01de88912a962aeb4d9b8962c82b2d1a5f2f8166"
links: [projection-upgrade-purge, update-transaction, version-policy]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# 과거 프로젝트 기준본 수용 범위

0.9.2 표시 블록은 저장된 Markdown 백엔드 사용, 한 번 적용으로 사용자 변경 기록.
읽기 전용 PortareFolium 사본에서 조사·미리보기·적용·검사·원본 보존·변조 거부 통과.
REL95-004에 0.9.5-test.15 공개 수용 보존, test.4 대기 해소. 과거 근거로 0.11.0 수용 대체 금지.

0.9.1 이후 모든 공개 안정판에 갱신 경로와 실제 구버전 CLI 표본 필수. 누락 시 출시 후보 검사 실패.
Windows에서 0.10.3까지 아홉 버전의 0.11.0 갱신·사용자 내용 보존·실패 원복·중단 복구 통과.
모든 과거 설정 조합 증명은 제외. 공개 실행 파일의 실패 주입 기능 제외.
