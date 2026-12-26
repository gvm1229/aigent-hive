---
schema_version: 1
pair_id: windows-native-version-output
topic_slug: windows-native-version-output
language: ko
counterpart: ../en/windows-native-version-output.md
title: "Windows 실행 파일의 버전 문자 해석"
summary: "정확한 버전 출력의 UTF-8 해석과 호출자 문자 설정 복원"
tags: [encoding, installation, windows]
aliases: []
sources:
  - "repo:scripts/install.ps1#sha256:1495555237c83dfd0b6e38ccd5b71f9349bdee362fbc24c25621af67e085d10e"
  - "repo:tests/results/runs/20261029T223136-9775bcc685b1.md#sha256:0026fabac51fcd69914724f52efcbe3dc2b84aa9370f5f0ca8c389b657914806"
  - "repo:tests/results/runs/20261029T223512-967275e97cca.md#sha256:edb5ca20375ade65d829c7df22a353456f0d4e7f1c5b517ef848ba42597d93a4"
links: [windows-direct-replacement, windows-powershell-module-isolation]
reviewed_revision: "git:a03c6a2e91d14f04e159aa2009a72ad8fa799f15"
status: active
---

# Windows 실행 파일의 버전 문자 해석

Windows 설치기의 실제 --version 출력(후보와 기존 직접 설치 모두)은 UTF-8 해석 후 정확한 버전 대조. JSON 결과를 먼저 확인하고, 이 결과가 없는 옛 버전은 언어와 무관하게 이름·버전·시험판 번호·날짜만 비교(OV170-362). 기존 설치 확인 누락으로 test.20 직접 설치 갱신 거절(OV170-089). PowerShell5.1의 CP437 해석에서 가운데 점이 두 글자로 변해 정상 공개0.14.0-test.2 거부 재현. 해당 호출 동안만 Console.OutputEncoding 변경, finally에서 원래 설정 복원. 다른 버전·종료 실패 거부 유지. 공개 바이너리 조회와 PowerShell5.1/7 자식 출력으로 문자 해석·복원 검증, 전체 설치 수용과 구분. 출처:0.14.0 첫 갱신 완료 요청.
