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
  - "repo:crates/hive-cli/src/update_activation.rs#sha256:dcd13b29fb49cbaaf6b71f58767d6c5a056f8e60a517cee53fa564197fd24037"
  - "repo:crates/hive-cli/src/user_install.rs#fn:action_name#sha256:b378be099151ced7ba6b8cc78545a863ee05474eda3e577ebaa736e8c9d9fd23"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:plan_user_projection#sha256:1e8686f4627875ef535b895f6d7576945d6815c0fe59c998d55c6d8981be849d"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:projection_base_files#sha256:d8088a371352cd817eaba15ca19abdfc0cdb7c0f2dc277b0dd9f3f86a976bd31"
  - "repo:crates/hive-cli/src/user_setup.rs#fn:validate_user_projection#sha256:dac9fd2973e0999c54207ebb61207591b3334110b2412faf41e8b0718592a5b8"
  - "repo:docs/research/usage-upgrade-0.13.1.md#sha256:34eef7d725766ab1de07923d443623df1dd10b4e681950db813488249db2ace4"
  - "repo:scripts/accept-public-hive.py#sha256:3dee15eea5f5f82f69de233c8190a7da747204ae762e27d4e8f3c6ef1d48f42d"
links: [interactive-binary-update, multi-host-user-install, projection-upgrade-purge]
reviewed_revision: "git:319ac812a6905a9810fdec56f81f0dc605b80895"
status: active
---

# 사용자 투영 자동 갱신

- 인증된 기존 호스트: `update --apply`와 `UpdateHiveUser`, 빈 설치의 초기 설정: `install --apply`와 `InstallHiveUser`
- 두 경로의 검증 결과: `ValidateHiveUser`
- M2 macOS 공개 `test.14 → test.15`: 버전 전환·설정·설치·검증·갱신 확인·갱신·최종 검증 성공
-0.13.1은 새 사용자 갱신 실행 파일에서 활성 감시도 교체. 선택·기록 보존, 미완료 전환의 성공 표시 금지

- 공개0.13.0의 부분 선택도 알려진 묶음 전체로 인증, 미선택 Skill 요구 제외. 설정·지식·기록 보존 확인
- Windows 감시 갱신은 이전 감시기 종료 확인 뒤 기록 형식 전환, 현재 앱의 활성·비활성 보존 갱신 확인
