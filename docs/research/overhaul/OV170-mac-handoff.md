# 0.17.0-test.5 Mac 인계 — 실제 Mac 세션 시작점

- 작성: 2026-12-01 Windows 11 Pro 세션. 기준 브랜치 `build/0.17.0-test.5`(PR [#144](https://github.com/gvm1229/aigent-hive/pull/144))
- 이유: GitHub CI의 macOS 작업 "Transfer windows-latest to macos-latest"가 6회 연속 러너 미배정으로 취소. GitHub 기록 문구는 "The job was not acquired by Runner of type hosted even after multiple attempts"와 macOS arm64 러너 용량 부족 알림. 실행 단계 0개, 시험 코드 미실행. 같은 실행의 다른 macOS 작업(Platform smoke, Transfer producer)과 Windows·Linux 작업은 통과
- 2026-12-01 갱신: CI의 macOS 작업이 재실행에서 통과하고 PR #144 병합, `0.17.0-test.5` 게시·세 OS 공개 수용 통과(run `46529281526`). 유지관리자 결정으로 1–4단계 생략. 남은 Mac 작업은 5단계뿐
- 목표(당시): 실제 Mac에서 같은 시험을 직접 실행해 macOS 동작을 증명하고, 통과하면 PR #144 병합과 test.5 게시 진행
- 규칙: [0.17.0 local 인계](OV170-local-handoff.md)의 금지·승인 규칙 그대로. `claude -p`, 공급자 API 호출, 자격 증명 파일 작성·검사, 에이전트 전역 설정 직접 수정 금지. 정식 출시(main 통합, stable tag, npm `latest`) 금지
- 승인 상태: PR #144 병합과 `0.17.0-test.5` 게시는 사용자 승인 완료("Rework, then publish"). 커밋 작성자·커밋한 사람은 정확히 `Hojin Jeong <hojini1229@gmail.com>`, AI 공동 작성자 줄·생성 표시 금지

## 0. 먼저 CI 재확인

6번째 재실행(run `46459522687`)은 2026-12-01 통과(러너 배정 성공). 따라서 2단계는 CI 대체가 아닌 실제 Mac 추가 증명. 병합 전 아래 명령으로 모든 검사 통과 재확인. Windows 산출물 `transfer-windows-latest` 보관 기한은 2027-02-28.

```bash
gh pr checks 144 --repo gvm1229/aigent-hive
```

## 1. 준비

```bash
git fetch origin
git switch build/0.17.0-test.5
git pull --ff-only
rustup toolchain install stable
python3 --version
gh auth status
```

## 2. CI의 macOS 수신 시험을 Mac에서 직접 실행

CI 작업 `transfer-consume`(macos-latest)와 같은 명령. Windows가 만든 묶음은 CI의 `transfer-windows-latest` 산출물에서 내려받기.

```bash
rm -rf tests/work/transfer-input tests/work/transfer-consumer
gh run download 46459522687 --repo gvm1229/aigent-hive -n transfer-windows-latest -D tests/work/transfer-input
python3 scripts/test-artifacts.py run --purpose '이전 수신 바이너리' --path target/debug --command cargo build -p hive-cli --locked
python3 scripts/test-artifacts.py run --purpose '다른 운영체제의 여러 묶음 통합 복원' --path tests/work/transfer-consumer --command python3 scripts/qualify-knowledge-transfer.py consume --multi --hive target/debug/hive --work tests/work/transfer-consumer --input tests/work/transfer-input --require-cross-os
```

- 산출물이 만료되었거나 없으면 Windows 세션에 새 생산 요청, 또는 `.github/workflows/ci.yml`의 `transfer-produce`를 Windows에서 실행
- 추가 확인(권장): 전체 단위 시험 `cargo test --workspace --locked`. 실패하면 실패 이름과 출력 전체 기록

## 3. 결과 기록과 병합

- 결과 파일: `docs/research/overhaul/OV170-test5-macos.md`. 기록 항목은 macOS 버전, 칩(arm64·Intel), 실행 명령, 종료 코드, `receipt.json` 요약, 통과·실패 판정, 증명 범위(Windows→macOS 지식 이전 복원)와 미증명 범위
- 기록 커밋을 `build/0.17.0-test.5`에 푸시. 문서만 바뀌므로 제품 지문(`product_tree_sha256`)은 그대로. 확인 명령 `python3 scripts/check-test-release-gate.py --product-version 0.17.0 --package-version 0.17.0-test.5 --output json`, 기대값 `"status": "authorized"`(2026-12-01 Windows에서 head `6e5b6669` 기준 확인)
- 병합: 기록 커밋의 CI가 모두 통과하면 `gh pr merge 144 --repo gvm1229/aigent-hive --merge`. "Protected merge gate"가 macOS 러너 미배정으로만 실패하고 Mac 직접 시험이 통과했으면 실패 작업만 재실행(`gh run rerun <run-id> --failed`) 뒤 병합. 다른 검사 실패가 섞여 있으면 병합 중단 후 원인 수정

## 4. test.5 게시

`develop`에서 차례대로 실행. 각 단계가 끝난 뒤 다음 단계 시작.

1. Release candidate: `product_version` `0.17.0`, `package_version` `0.17.0-test.5`, `channel` `test`, `release_date` 실행 당일
2. Publish npm distribution. 종료 코드 6 뒤 409 staged 오류면 `npm view aigent-hive@0.17.0-test.5` 확인 뒤 복구 재실행
3. Public test acceptance

- 주의: 게시 작업도 GitHub의 `macos-15`·`macos-15-intel` 러너 사용. 같은 용량 부족으로 멈추면 1시간 뒤 실패 작업만 재실행. Mac에서 만든 바이너리를 게시본으로 대신 올리기 금지(서명·출처 증명이 CI 전용)
- npm `latest`는 `0.16.1` 유지. 확인 명령 `npm view aigent-hive dist-tags`

## 5. 실제 Mac에서만 가능한 남은 확인

| 항목 | 단계 | 기대 결과 |
| --- | --- | --- |
| OV170-051 macOS | test.5 설치 뒤 사용자 폴더(`/Users/<name>`) 세션, 다른 폴더 첫 세션, `.hive/` 프로젝트 세션 | 사용자 폴더는 질문 없이 `~/hive-workspace/<날짜>-<이름>/` 사용, 다른 폴더는 한 번만 질문, 프로젝트는 질문 없음 |
| OV170-014 macOS | Claude Code·Codex CLI의 Hive Skill 목록 | 33개 이름 표시 |

- 설치 전 백업: `~/hive-backups/<날짜>-pre-0.17.0-test.5/`에 `~/.hive`와 에이전트 폴더 복사, 파일 수와 지문 기록

## Windows 쪽 남은 일(이 Mac 세션 범위 밖)

- test.5를 Windows PC에 설치 뒤 재확인: `hive update` 종료 코드 0, 이전 안내 줄, Antigravity 콜백, 자동 등록, 작업 폴더 규칙, Discord 채널 선택 설정
- OV170-005·053·008 실제 봇 확인, Codex 단계는 2026-12-15 이후
- 정리: `Documents/ov170-051-other-folder`, 원격 `docs/cloud-env-probe` 브랜치, `.claude/worktrees` 작업트리
