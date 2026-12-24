---
schema_version: 1
pair_id: windows-candidate-check
topic_slug: windows-candidate-check
language: ko
counterpart: ../en/windows-candidate-check.md
title: "GitHub Actions의 Windows 후보 확인"
summary: "번호 시험판 후보는 유지관리자 PC 대신 GitHub Actions Windows 실행기의 임시 사용자 폴더에서 확인"
tags: [ci, release, windows]
aliases: ["Windows 후보 영수증"]
sources:
  - "repo:.github/workflows/release-publish.yml#sha256:a2502b19abaa4e2065a1fc92ee4fc8ca3d38cb6e17246cd918012fcbafd7d7d4"
  - "repo:.github/workflows/release.yml#sha256:18c44204dff1dbdc0145097f86393aa56be685ff172c0478f8f074143a515ec6"
  - "repo:scripts/check-test-release-gate.py#sha256:71655538ac3e730983ff9cc76bb1f30d904ddac5e22895daedeef29b7ba3cfcd"
  - "repo:scripts/qualify-real-host-clients.py#sha256:95b8e49d6d668a330ab235fe4e83d810b5db5e3315082c92d1af0c5bba19c766"
links: [automatic-test-release-gate, release-verification]
reviewed_revision: "git:4f1ec88842fa290c9e6fa40de3394b6624b06076"
status: active
---

# GitHub Actions의 Windows 후보 확인

2026-12-18부터 번호 시험판 후보 확인에 유지관리자 PC 불필요. `Release candidate`의 `windows-candidate-check`가
그 run의 Windows npm 꾸러미를 임시 사용자 폴더에 설치하고 실제 Claude Code·Codex CLI로 새 설치·호스트 확인·
직전 판에서 갱신 확인. 비밀값·로그인 없음. 영수증은 run·커밋·꾸러미 지문에 묶이고 게시가 확인.
Antigravity·새 Claude 세션은 이유와 함께 미확인, 실제 PC 일은 `local-task` 이슈. Claude Code는 반드시 통과, 아니면 후보 거부. 이 작업 전 run은 커밋된 PC 영수증 필요.
