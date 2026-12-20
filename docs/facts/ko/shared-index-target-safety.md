---
schema_version: 1
pair_id: shared-index-target-safety
topic_slug: shared-index-target-safety
language: ko
counterpart: ../en/shared-index-target-safety.md
title: "공유 색인 대상 경로 안전"
summary: "공유 지식 명령은 정규화 전 연결된 소비자 대상을 거부하고 폐기된 프로젝트 stale 표지를 무시."
tags: [index, security, symlink]
aliases: ["공유 지식 대상 보호", "과거 stale 표지"]
sources:
  - "repo:crates/hive-cli/src/knowledge.rs#fn:read_only_target_is_source#sha256:871c2e4e94712f9fc773f8ef45983e035082f6fc51f76f6654c9711561a9ab54"
  - "repo:crates/hive-cli/src/knowledge.rs#fn:remove_legacy_project_indexes#sha256:80a88e40d5aa85079c969723dab56ceab0095538dadad9deb966cb5dc390a0f6"
  - "repo:crates/hive-cli/src/knowledge.rs#fn:shared_mutation_target#sha256:598e082ba81bc1bf44be44765ec588d43158536816074f00e5720807315e83d9"
links: [knowledge-storage, shared-index]
reviewed_revision: "git:2c804e7809832adcdd9cba8ec1cfd8f4e0bffb6e"
status: active
---

# 공유 색인 대상 경로 안전

공유 지식 질의·변경: 입력한 소비자 대상의 기존 경로 요소를 정규화 전에 검사하고
symbolic link 포함 시 거부. 폐기된 프로젝트 로컬 `.hive/index/.stale` 표지: 공유
질의·재구축에서 읽기·변경 없음. 완료 기준: 등록 프로젝트 연결 별칭은 프로젝트
변경 없이 실패, 과거 표지 연결은 공유 색인 작업 성공 중에도 byte 보존. 요청 배경:
권한 없는 로컬 Windows 환경에서 미실행됐던 연결 검사의 운영체제별 CI 실패.
