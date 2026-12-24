---
schema_version: 1
pair_id: windows-namespace-gate-timeout
topic_slug: windows-namespace-gate-timeout
language: ko
counterpart: ../en/windows-namespace-gate-timeout.md
title: "Windows namespace gate timeout"
summary: "부하가 있는 CI setup에 모든 운영체제에서 최대 30초를 허용하는 foreign-namespace gate."
tags: [ci, test, windows]
aliases: ["Windows setup timeout"]
sources:
  - "repo:tests/conformance/contracts/test_setup_ownership_gates.py#sha256:9d11f0308108b1bc29cc299537a74153d4b6a32ff5a6cea3b5e3adc1e8540a1b"
links: [test-fault-isolation]
reviewed_revision: "git:2c804e7809832adcdd9cba8ec1cfd8f4e0bffb6e"
status: active
---

# Windows namespace gate timeout

Windows test: FIFO probe 부재로 loaded CI setup에 30초 허용, exact before/after
namespace snapshot을 읽기·쓰기 판정 기준으로 사용.
POSIX(2026-12-20부터): 같은 30초. FIFO에 막힌 읽기는 끝나지 않아 30초로도 감지 가능. 이전 10초 제한은 정상 Linux CI setup이 10초를 조금 넘어 PR #486을 두 번 실패시킴(통과 실행 측정값 9.8초).
수용 기준: Windows targeted 반복 실행과 전체 gate module PASS.
목적: 정상적인 느린 setup의 forbidden namespace read 오판 방지.
