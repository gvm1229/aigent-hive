---
schema_version: 1
pair_id: automatic-user-projection-refresh
topic_slug: automatic-user-projection-refresh
language: ko
counterpart: ../en/automatic-user-projection-refresh.md
title: "사용자 투영 자동 갱신"
summary: "0.9.5 직접 설치 갱신의 mode별 사용자 설치 action 검증과 공개 갱신 버전 전이 기록"
tags: [installation, migration, projection, update]
aliases: ["갱신 뒤 투영 refresh"]
sources:
  - "repo:crates/hive-cli/src/update_activation.rs#sha256:3ac22785c2b663de39622483880ce136c1b3a65486bd5872b3d5deb3d4175664"
  - "repo:crates/hive-cli/src/user_install.rs#fn:action_name#sha256:b378be099151ced7ba6b8cc78545a863ee05474eda3e577ebaa736e8c9d9fd23"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:plan_user_projection#sha256:d3725cff994b08241a3d6c1363bf39be3a893e94eacf5e3c1f81cad5b3b325c3"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:projection_base_files#sha256:80ad9aa3e7ef1f48219b47dca2d1145cb9671767ec3e9b2e8871932ccf229792"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:validate_user_projection#sha256:c5250124e1e786e069cea6aced77b35d26739c848abf8e365570d480708c6353"
  - "repo:docs/research/usage-upgrade-0.13.1.md#sha256:34eef7d725766ab1de07923d443623df1dd10b4e681950db813488249db2ace4"
  - "repo:scripts/accept-public-hive.py#sha256:a7673f78fdd0493b8bdf13181dc95ccd1f956c37f1ca43204504838350e53578"
links: [interactive-binary-update, multi-host-user-install, projection-upgrade-purge]
reviewed_revision: "git:f9a891655ff47acbdc14aff7f8577a9b28217c7e"
status: active
---

# 사용자 투영 자동 갱신

- 인증된 기존 호스트: `update --apply`와 `UpdateHiveUser`, 빈 설치의 초기 설정: `install --apply`와 `InstallHiveUser`
- 두 경로의 검증 결과: `ValidateHiveUser`
- M2 macOS 공개 `test.14 → test.15`: 버전 전환·설정·설치·검증·갱신 확인·갱신·최종 검증 성공
- 0.13.1부터 새 사용자 갱신 실행 파일이 활성 감시도 교체. 선택·기록 보존. 0.17.0부터 감시를 다시 켜지 못하면 갱신 실패 대신 알림

- 공개0.13.0의 부분 선택도 알려진 묶음 전체로 인증, 미선택 Skill 요구 제외. 설정·지식·기록 보존 확인
- Windows 감시 갱신은 이전 감시기 종료 확인 뒤 기록 형식 전환, 현재 앱의 활성·비활성 보존 갱신 확인
