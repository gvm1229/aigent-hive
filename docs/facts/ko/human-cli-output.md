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
  - "repo:.agents/directives/02-architecture.md#sha256:4c0dbdcd2149389edd2da95ca3e91a7bfc2929fb1c37cf7f93f647e606da042e"
  - "repo:crates/hive-cli/src/human_output.rs#sha256:ced8aa072d57cbbd8f666d2c9da1db1eb1c6f196ce2396a316a60a8a2552310a"
  - "repo:crates/hive-cli/src/main.rs#fn:check_target#sha256:de56a9256f885875ca5e72faa3b23e7e086edcf5328d14d3db3945d8d96ad304"
  - "repo:crates/hive-cli/src/main.rs#fn:dispatch#sha256:4c8f544bf7e7e7ec70e556cdd37a15ce1fd92dceece5c5809aa7cfc1cd85b8bf"
  - "repo:crates/hive-cli/src/main.rs#fn:doctor#sha256:7a892604a919366256cf930071a078341cc56794233269b4af37d755ffe56836"
  - "repo:crates/hive-cli/src/main.rs#fn:run_human#sha256:bddcb2bdb5bf00bc133ef136a76fe955969ddbbc8ec60e696a3e00b5f13ddda6"
  - "repo:crates/hive-cli/tests/human_output.rs#sha256:6173c1b52f810ab99f829928e4e0469b90a1dbe67614176ab3f8bbc92c4268a9"
links: [inert-summon-contract, usage-threshold-provenance]
reviewed_revision: "git:f9a891655ff47acbdc14aff7f8577a9b28217c7e"
status: active
---

# CLI 사람용 출력

0.15.1 미발행 소스의 사용자용 명령 기본값: 설정한 한국어·영어의 결과·변경값·파일·복구·다음 행동 안내. 공통 출력기 사용, --output json의 기존 지원 스키마·값·종료 코드 보존. 기존 JSON 미지원 요청의 거부 유지, 단 0.15.3부터 doctor·check-target, 0.17.0부터 --version은 JSON 결과 지원. 내부 작업자 이름과 hook·policy hook·usage capture·Discord inbound 명령은 항상 기존 기계 프로토콜 유지. usage show·설정 요약의 JSON 인자 필수 조건 제거. 실제 설치·정식 공개 완료의 근거와 구분.
