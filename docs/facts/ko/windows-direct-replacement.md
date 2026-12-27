---
schema_version: 1
pair_id: windows-direct-replacement
topic_slug: windows-direct-replacement
language: ko
counterpart: ../en/windows-direct-replacement.md
title: "Windows 직접 교체와 옛 사본 정리"
summary: "검증한 갱신 완료와 정확한 옛 사본의 제한된 정리"
tags: [installation, update, windows]
aliases: []
sources:
  - "repo:crates/hive-cli/src/update_activation/direct_replacement.rs#sha256:3676229364db8b1bd31349da5d4415042dbcdce8e63cb92e8953af86dacc40e4"
  - "repo:tests/results/runs/20261028T145420-9c52bbfb7ef7.md#sha256:7b3faecc2237ab66cb606251706dbb748dd8b76e4be09d677587827623463e1d"
  - "repo:tests/results/runs/20261028T150434-59ea1195546c.md#sha256:57e83b84a6f8abb170de3c9fdc4cb1bdc8946b1640cc65ab023aac810824dc0b"
links: [interactive-binary-update]
reviewed_revision: "git:3ee8193d37b842ec45c87c1dcde70c18843c0694"
status: active
---

# Windows 직접 교체와 옛 사본 정리

0.14.0부터 본체·설정 검증 후 부모 종료, 기록된 옛 사본만 종료 뒤 정리. 대기와 삭제 확인 구분. 기록은 폴더 식별자·버전·전후 지문 결합, 전용 잠금 파일 사용, 재개 때 재설치 없음.

0.17.0부터 일반 명령도 게시가 끝난 교체를 마무리. 게시 전 교체와 실행 중인 옛 프로그램은 파일 보존, `hive storage`에 표시.

격리 Windows와 로컬 파일 시험 통과. 공개 서명·실제 앱 제어는 별도 근거 필요.
