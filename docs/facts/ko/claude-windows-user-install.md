---
schema_version: 1
pair_id: claude-windows-user-install
topic_slug: claude-windows-user-install
language: ko
counterpart: ../en/claude-windows-user-install.md
title: "Claude Windows 사용자 설치"
summary: "Claude 명령의 일반 Windows 경로 전달과 제한된 안전 오류 진단."
tags: [claude, installation, windows]
aliases: []
sources:
  - "repo:crates/hive-cli/src/usage.rs#fn:read_bounded#sha256:421e80433534122ca6897c864611bbbe0177723264be246577277f9ae572202f"
  - "repo:crates/hive-cli/src/usage.rs#fn:receive_output#sha256:f3de02e0abfaa155ce8cf85d540362b3981cbc9128d00ea869dda5baf2de618e"
  - "repo:crates/hive-cli/src/usage.rs#fn:spawn_bounded_reader#sha256:2c24ec9a951a6a53845bad20bbf954bd5f32473081898f02ffb83a37e06ae273"
  - "repo:crates/hive-cli/src/user_install.rs#fn:activation_commands#sha256:868b282e12fd1799df972a57545750585467680ee4a3866559a462e9b8948432"
  - "repo:crates/hive-cli/src/user_install/host_state.rs#sha256:12949771a16ce0459df61090024627844baf6466eb75855e9ab280a3a86c497e"
  - "repo:scripts/qualify-claude-user-install.py#sha256:5a1107f92231392d75016fb0e345d64da16b6f27615b70e45142bf012d29eeb3"
  - "repo:tests/results/legacy/af6a478d5074c2d3a277.md#sha256:ff1b2012dc26150493fa439cf4eab9f546d64549640d94622d9e1ee9704ff9bd"
  - "repo:tests/results/runs/20261001T234717-11673280f355.md#sha256:72fa345ddb6e4feff83592041055cf32edb4a3bd3347cee6a5af5423328ea692"
links: [multi-host-user-install, supported-hosts]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# Claude Windows 사용자 설치

Windows 확장 경로의 파일 검사 통과와 Claude 마켓플레이스 등록 거절 차이. 내부 파일 접근의 정규 경로 유지, Claude 명령 인자만 일반 경로로 변환. 등록 전 파일 기록, 실패 뒤 복구에 따른 파일 부재 가능성.

명령 실행기의 제한된 오류 출력·종료 코드 수집. 고정 오류 분류와 출력 길이·지문만 표시, 원문 비노출. 소유권 불명확 중단의 외부 상태·복구 기록 보존.

갱신은 `plugin update` 대신 `plugin uninstall` 뒤 `plugin install`. Claude Code가 같은 판 문자열의 갱신을 건너뛰고 같은 판 이름 캐시 폴더를 다시 쓰기 때문. 플러그인 판은 빌드의 패키지 판(시험판 `0.17.0-test.N`, 정식판 `0.17.0`). 실패 되돌리기는 파일 복원 뒤 이전 판으로 다시 맞춤.

반복 가능한 실제 CLI 격리 시험: 일반·공백·한글 경로, 설치·검증·재설치·갱신과 외부 자료 보존. 실제 대화의 스킬 발견·모델 질문은 CLI 시험의 증명 범위 밖.

공개 `0.11.1-test.6`·Claude `2.1.163` 통과.
