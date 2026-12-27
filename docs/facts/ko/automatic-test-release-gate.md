---
schema_version: 1
pair_id: automatic-test-release-gate
topic_slug: automatic-test-release-gate
language: ko
counterpart: ../en/automatic-test-release-gate.md
title: "번호 시험판 자동 게시 gate"
summary: "완료된 승인 제품 milestone의 시험판 자동 게시·수용, source-only 변경·동일 제품의 후보 생성 차단"
tags: [automation, product, release]
aliases: ["번호 공개 시험 gate"]
sources:
  - "repo:.agents/directives/references/ci-and-candidates.md#sha256:4cd96949122de97cb40b378ca77d17d11550922a904d29e9a082cad355a5d815"
  - "repo:.github/workflows/release.yml#sha256:a9c1a8818c89eb9f2f9829ed5273644d7167c0c256e0df77ff645743e75214d5"
  - "repo:docs/public-test-product.json#sha256:5b06c1f6a99ee71b9cd6eda8c04cdfa90ab91b9b222645b2d2305d905b8fe017"
  - "repo:scripts/check-test-release-gate.py#sha256:71655538ac3e730983ff9cc76bb1f30d904ddac5e22895daedeef29b7ba3cfcd"
links: [source-development, v0-9-full-release]
reviewed_revision: "git:140913559ab6a428546e25fba7c7efbb775e5eef"
status: active
---

# 번호 시험판 자동 게시 gate

번호 시험판은 별도 승인 없음. milestone 완료 때 `docs/test-release-intent.json`에 다음 번호·완료 plan ID·제품 지문 기록.
`check-test-release-gate.py`로 의도·마지막 수용 제품·후보 비교. 새 제품 byte만 후보·게시·공개 수용 진행.
동일 제품과 문서·사실·source-only Skill·시험·CI 변경은 거부. 안정판 명시 승인 유지.

게시에는 같은 SHA의 CI 통과 필요. 후보 생성은 CI와 동시 가능. 재시도 입력 변화 기록, 같은 실패군 재발 시 전체 실패 작업 조사.
