---
schema_version: 1
pair_id: human-cli-output
topic_slug: human-cli-output
language: ko
counterpart: ../en/human-cli-output.md
title: "CLI 사람용 출력"
summary: "사용자용 명령의 쉬운 기본 안내와 명시적 기계 프로토콜의 기존 계약 보존."
tags: [cli, compatibility, output]
aliases: ["human-readable CLI"]
sources:
  - "repo:.agents/directives/02-architecture.md#sha256:2cbc5fcb7025df02b59414348c870af07926fde210465cbfc06f13bb8133df2d"
  - "repo:crates/hive-cli/src/human_output.rs#sha256:c825ae978f2734cd2b62eebffac8b4ddf52b16c5503d5318cc7dd12c63f6a84a"
  - "repo:crates/hive-cli/src/main.rs#fn:check_target#sha256:de56a9256f885875ca5e72faa3b23e7e086edcf5328d14d3db3945d8d96ad304"
  - "repo:crates/hive-cli/src/main.rs#fn:dispatch#sha256:ff5b9b15f8f39de32c57e210d877f2207a8f2974ca8d3f7a611bba0ee6c3b6c9"
  - "repo:crates/hive-cli/src/main.rs#fn:doctor#sha256:c4717cc74f1404f7900e21bff200061e4c21cc9ea6ab9b49b1907baa765c2c7f"
  - "repo:crates/hive-cli/src/main.rs#fn:run_human#sha256:bddcb2bdb5bf00bc133ef136a76fe955969ddbbc8ec60e696a3e00b5f13ddda6"
  - "repo:crates/hive-cli/tests/human_output.rs#sha256:bcfc4e23cf06ddd82244201adffbbd13a04764886d08a88ed1863ab39b5c6474"
links: [inert-summon-contract, usage-threshold-provenance]
reviewed_revision: "git:43dad991f214a9afdc50524cf2b7f32c22ae46a1"
status: active
---

# CLI 사람용 출력

0.15.1 미발행 소스의 사용자용 명령 기본값: 설정한 한국어·영어의 결과·변경값·파일·복구·다음 행동 안내. 공통 출력기 사용, --output json의 기존 지원 스키마·값·종료 코드 보존. 기존 JSON 미지원 요청의 거부 유지, 단 0.15.3부터 doctor·check-target은 JSON 결과 지원. 내부 작업자 이름과 hook·policy hook·usage capture·Discord inbound 명령은 항상 기존 기계 프로토콜 유지. usage show·설정 요약의 JSON 인자 필수 조건 제거. 실제 설치·정식 공개 완료의 근거와 구분.
