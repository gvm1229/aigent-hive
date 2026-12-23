---
schema_version: 1
pair_id: shared-index
topic_slug: shared-index
language: ko
counterpart: ../en/shared-index.md
title: "User-root shared index"
summary: "Enabled global·project Markdown의 user-root SQLite projection 1개."
tags: [index, knowledge]
aliases: ["Shared knowledge index"]
sources:
  - "repo:crates/hive-cli/src/knowledge.rs#fn:acquire_shared_operation_lock#sha256:852f903002eadea5dcd0c10f454dea7400353b9a4e7573cb6bfc637887a1e01b"
  - "repo:crates/hive-cli/src/knowledge.rs#fn:finish_shared_mutation#sha256:501232d67d2a1d04fc0910e97ea4ea6e4c0b68ff73b9ea857834f4f6512706e3"
  - "repo:crates/hive-cli/src/knowledge.rs#fn:run_ingest#sha256:071ca05fb4411b19b32520c6bd34003cd5e73df30ec1081e60c1398b5d9d280a"
  - "repo:crates/hive-wiki/src/lib.rs#sha256:054d0c6b3eea7c7082f8f005f035619e3a5440e8612fde56181cec5c327bc281"
  - "repo:crates/hive-wiki/src/store.rs#fn:acquire_shared_operation_lock#sha256:71046b60f6753bb233c2935c10984843a505fe9e8c2abad6d9bf42705760cd23"
  - "repo:crates/hive-wiki/src/store.rs#fn:publish_rebuild_locked#sha256:328b1fa51acdc728434a872bd937e267b78a59cc18bc59bc5b3780ce42f56512"
  - "repo:crates/hive-wiki/src/store.rs#fn:rebuild#sha256:357ab62b96fd5e43c8f74ae06f60e0853e2a867e4556de9286408ccc80f477a5"
  - "repo:docs/decisions/ADR-0012-global-onboarding-shared-index.md#sha256:dea6123b7b193eb760a37b198566f9318d868fd7035491ac10756de0d4315530"
links: [knowledge-storage, project-onboarding]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# User-root shared index

Enabled user·project Markdown의 projection: user root 아래 disposable SQLite 1개.
Project별 canonical·derived database 생성 0개.
공유 정본 변경은 준비부터 정본 쓰기와 SQLite 재구축이 끝날 때까지 사용자 루트의
작업 잠금을 유지. 별도 내부 게시 잠금은 이 작업 중에도 사용 가능. 따라서 다른
프로세스가 첫 작업의 dirty journal을 관찰하거나 대체하지 못함. 수용 기준: Windows
CI를 포함한 동일 Wiki page 병렬 ingest 및 병렬 추출·통합 회귀 시험 통과. 요청 배경:
다른 플랫폼 검사는 통과했지만 PR #18의 Windows Phase 1 적합성 검사에서 이 경쟁
상태 확인.
