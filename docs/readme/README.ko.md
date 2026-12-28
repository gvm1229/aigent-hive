# Aigent Hive

> **옛 Hive에서 갱신이 막히면** `npx -y aigent-hive@latest update --confirm` 실행. 최신 Hive를 바로 실행해 전역 설치를 바꾸고 설정과 등록된 프로젝트를 새 구조로 옮김.
> `hive update`가 실패하거나 미완료 안내가 나오면 [업데이트 안내](https://aigent-hive-website.vercel.app/ko/update/)의 순서대로 진행. 설정과 지식은 보존.

<p align="center">
  <img src="../assets/branding/hive-readme-banner-ko.png" alt="hive — 모든 프로젝트를 위한 지속적 맥락" width="100%">
</p>

> Codex, Claude Code(검증 전), Gemini Antigravity를 위한 provider-neutral 로컬 harness.

**믿고 맡기면 끝내고, 중요한 질문은 마지막에.**
0.17.0에서 들어오는 작업 방식이며 정식판 0.16.1에는 없음. 권한 확인 창, 꼭 필요한 질문과 승인, 사용량 한도에서는 멈춤 가능.
Claude Code와 Antigravity는 준비된 `/goal` 한 줄을 처음에 한 번 전송. 실제 앱의 여러 동작은 확인 전.
자세한 내용: [믿고 맡기기 안내](../guides/trusted-workflow.md).

[![Version](https://img.shields.io/badge/version-0.16.1-4C1)](../../Cargo.toml)
[![Rust](https://img.shields.io/badge/Rust-stable-000000?logo=rust)](../../rust-toolchain.toml)
[![License](https://img.shields.io/badge/license-Apache--2.0-green)](../../LICENSE)

[English](../../README.md) · [한국어](./README.ko.md)

<!-- AIGENT-HIVE:PUBLIC-STABLE version=0.16.1 release-date=2026-11-26 -->

Hive: 지금 쓰는 AI 코딩 앱에 같은 설정, 프로젝트 지식, Skill 선택, 사용량 모니터, 안전한 업데이트 제공.
모델 회사 API 키 요청·API 호출·앱의 모델 실행 대체 없음.

현재 stable `0.16.1`. 버전별 변경 내용은 [GitHub Releases](https://github.com/gvm1229/aigent-hive/releases) 참고.

## 현재 stable 설치

```console
npm install -g aigent-hive@0.16.1
```

npm 설치에만 Node.js·npm 필요, 설치된 `hive`는 독립 실행 파일. npm 없이 설치할 때는 셸별 직접 설치:

```sh
# macOS·Linux
curl --proto '=https' --tlsv1.2 -LsSf https://unpkg.com/aigent-hive@0.16.1/install.sh | sh
```

```powershell
# Windows PowerShell 5.1 이상
irm https://unpkg.com/aigent-hive@0.16.1/install.ps1 | iex
```

```bat
:: Windows 명령 프롬프트
curl.exe -fLo install-aigent-hive.cmd https://unpkg.com/aigent-hive@0.16.1/install.cmd && install-aigent-hive.cmd
```

직접 설치는 해당 버전의 SHA-256 확인, npm·Node.js·PowerShell 7 불필요. 설치 뒤 `hive --version` 결과:

```text
AIgent Hive v0.16.1 (released 2026-11-26)
```

## 첫 설정

1. 대화형 터미널에서 `hive update` 실행, 쓰는 AI 앱 선택과 설정 질문 답변. 적용 전 변경 미리보기, 프로젝트 변경 없음
2. AI 앱에서 프로젝트를 열고 프로젝트마다 한 번 아래 요청 붙여 넣기:

   ```text
   Configure the local Aigent Hive harness for this project. Use my existing global Hive preferences, inspect only this project, show the exact write preview, and ask me only about choices that require my approval.
   ```

   앱이 그 프로젝트에서 열려 있지 않으면 "this project" 자리에 프로젝트 절대 경로 사용.
   질문 취소는 동의 아님. 이 요청에 업데이트·선택형 외부 Skill·모델 회사 자격 증명 접근 권한 없음

<details>
<summary>선택: 사용자 범위 설치 전체를 AI 앱에 맡기기</summary>

```text
I want the optional one-prompt Aigent Hive setup. Work only at user scope; do not inspect,
initialize, or change any project, repository, folder, or current working directory.

Install the current stable release 0.16.1. The stable install guidance is
https://github.com/gvm1229/aigent-hive#install-the-current-stable-release.
Detect my operating system and active host (Codex, Claude Code, or Gemini Antigravity), asking
me if either is unclear. Check whether Node.js and npm are available. If they are missing,
give me the official OS-specific Node.js installation command and request any approval the host
requires before installing it. Then install the exact Hive release I selected using the official
method in the linked guidance, verify `hive --version`, then run `hive update` once and select
the active host when prompted.

Then begin interactive global setup in this conversation. For a first setup, ask only whether I
want English or Korean first; continue one question at a time. For existing settings, first ask
whether I want to change one setting or review everything. Do not start project setup afterward:
offer the separate project-setup prompt instead. Never ask for provider API credentials or install
an optional third-party Skill.
```

</details>

## 업데이트

대화형 터미널에서 `hive update` 실행. 새 버전 확인, 정확한 갱신 내용 표시, 승인 뒤에만 설치.
거절·입력 종료·`--confirm` 없는 비대화형 실행은 설치 변경 없음. AI 앱이 대신 갱신할 때는 사용자 승인 뒤
`hive update --non-interactive --confirm` 실행. 답을 기다리며 멈추는 일 없음. 승인 없는 업데이트 없음, 바꾸기 전 설정과 바뀔 파일을
`~/hive-backups`에 복사.

명령 결과는 읽기 쉬운 한국어·영어. 프로그램이 결과를 읽을 때만 `--output json` 추가.

## 다른 컴퓨터로 전역 지식 옮기기

`--user-root`는 `.hive` 폴더가 아닌 홈 폴더. 묶음 파일에는 옮길 수 있는 정본 지식만 포함하고
검색 색인·실행 상태·프로젝트 전용 지식·자격 증명·절대 경로는 제외. 다른 컴퓨터에서 SHA-256이 내보낼 때 값과
같은지 확인한 뒤 `--dry-run` 실행. 충돌·검증 오류가 없을 때만 `--apply`.

```sh
# macOS·Linux, 이 컴퓨터: 내보내기
hive knowledge export --user-root "$HOME" --scope global --bundle "$HOME/Downloads/hive.hivekb"
shasum -a 256 "$HOME/Downloads/hive.hivekb"
# 다른 컴퓨터: 확인, 미리보기, 적용
shasum -a 256 "$HOME/Downloads/hive.hivekb"
hive knowledge import --user-root "$HOME" --bundle "$HOME/Downloads/hive.hivekb" --dry-run
hive knowledge import --user-root "$HOME" --bundle "$HOME/Downloads/hive.hivekb" --apply
```

```powershell
# Windows PowerShell, 이 컴퓨터: 내보내기
hive knowledge export --user-root $env:USERPROFILE --scope global --bundle "$env:USERPROFILE\Downloads\hive.hivekb"
Get-FileHash -Algorithm SHA256 "$env:USERPROFILE\Downloads\hive.hivekb"
# 다른 컴퓨터: 확인, 미리보기, 적용
Get-FileHash -Algorithm SHA256 "$env:USERPROFILE\Downloads\hive.hivekb"
hive knowledge import --user-root $env:USERPROFILE --bundle "$env:USERPROFILE\Downloads\hive.hivekb" --dry-run
hive knowledge import --user-root $env:USERPROFILE --bundle "$env:USERPROFILE\Downloads\hive.hivekb" --apply
```

## 사용량 모니터

요금제 사용량을 재고, 기준 도달과 초기화를 알리고, 지금 큰 작업을 해도 좋은지 추천. 진행 중인 세션과
직접 시킨 일은 남은 0%에서도 계속. 보류 대상은 Hive가 스스로 시작하는 새 자동 작업뿐:

- 정한 남은 비율(기본 20%) 이하
- 주간 한도의 마지막 5%
- 초기화 직전

```console
hive usage monitor status
hive usage monitor set --tool claude --limit weekly --threshold 20
```

자동 작업자 실행은 꺼져 있고 이 버전에는 켜는 방법 없음. 아래 명령은 새 자동 작업 직전의 사용량 확인용이며
이 확인만으로 실행 승인 없음:

```console
hive usage check --target <project> --session-id <id> --process-id <pid> --output json
```

돈이 나가지 않게 하는 확실한 방법은 각 AI 앱 계정의 유료 사용 끄기.

## Gemini Antigravity 지원 범위

Hive는 Gemini Antigravity를 Codex·Claude Code보다 좁은 범위로 지원.

- **되는 일:** Hive가 Antigravity에 Skill과 지침을 설치. 이후 사람이 `agy`나 Antigravity 앱을 다른
  앱처럼 직접 사용. Antigravity가 스스로 보내는 사용량 숫자는 Hive가 확인
- **Hive가 Antigravity로 절대 하지 않는 일:** Hive가 스스로 Antigravity를 켜거나 조종하는 일. 작업자로
  일 맡기기, 다른 앱의 결과 검토·판정, 자동 재시작 모두 해당. Codex와 Claude Code는
  각자의 공식 명령줄·훅 기능이 이런 사용을 허용하므로 이 일들도 담당 가능
- **이유:** Google [Antigravity 약관](https://antigravity.google/terms)(2026-12-17 확인)은 수정하지 않은
  Antigravity CLI를 다른 도구에서 부르는 일은 허용. 다만 Antigravity 로그인 토큰을 다른 소프트웨어에서
  쓰는 일과 Antigravity를 모델 중계 서버로 바꾸는 일은 금지, 어기면 Antigravity 사용 정지 가능. 허용
  범위의 경계를 Hive가 아직 시험하지 않았으므로 이 일들을 항상 거부. 실수로 켤 수 있는 설정이 아닌
  고정 규칙. 자세한 내용은 [다른 AI 제공자와 Hive가 하지 않는 호출](#다른-ai-제공자와-hive가-하지-않는-호출) 참고
- **다른 도구에서 Gemini 모델 쓰기:** Google [Antigravity FAQ](https://antigravity.google/docs/faq/)는 제3자
  도구에 Google AI Studio나 Gemini Platform API의 Gemini API 키를 권장. Hive는 모델 제공자 API 키를
  묻거나 저장하지 않으므로 이 경로는 미제공

## 다른 AI 제공자와 Hive가 하지 않는 호출

AI 앱 사이의 호출 가운데 기술적으로는 가능해도 Hive가 일부러 빼 둔 호출 목록. 이유: 제공자 약관의
제한이나 불분명한 허용, 약관 위반 때의 계정 손실 위험. 아래 약관은 2026-12-17에 원문 확인. "약관 위반"
표현은 약관에 그렇게 적힌 경우에만 사용.

| 호출 | 약관 내용 | Hive의 처리 |
| --- | --- | --- |
| Hive나 다른 앱이 Claude 구독 로그인으로 `claude -p`(Claude Code의 비대화형 실행) 실행 | Anthropic [소비자 약관](https://www.anthropic.com/legal/consumer-terms) 3조: API 키 사용이나 Anthropic의 명시적 허용이 없으면 봇·스크립트 같은 자동 방식의 접근 금지. [Claude Code 법률 안내](https://code.claude.com/docs/en/legal-and-compliance): 구독 로그인은 Claude Code의 일반 사용용, Claude를 쓰는 제품은 API 키 사용, Anthropic은 사전 통지 없이 제재 가능. 두 문서 모두 이 호출의 허용·금지 명시 없음 | 약관이 분명히 허용할 때까지 사용 보류 |
| Hive가 `agy`나 Antigravity 앱을 작업자·검토자로 실행 | Google [Antigravity 약관](https://antigravity.google/terms) 6조: 수정하지 않은 Antigravity CLI의 헤드리스 실행은 다른 도구에서 불러도 허용. Antigravity 로그인 토큰의 다른 소프트웨어 사용, 모델 중계 서버로 바꾸기, 요금제 공유는 금지. 어기면 Antigravity 사용 정지 가능 | 사용 안 함: 허용 범위를 Hive가 아직 시험하지 않았고, 그때까지 유지관리자가 꺼 둠 |
| 앱의 로그인 토큰이나 자격 증명 파일을 읽거나 다시 사용 | Anthropic 법률 안내: Claude 로그인 토큰을 모으거나 저장하거나 중계하는 도구 금지. Antigravity 약관 6조 (a): 그 토큰의 다른 소프트웨어 사용 금지. OpenAI [Codex 로그인 안내](https://learn.chatgpt.com/docs/auth): `~/.codex/auth.json`을 비밀번호처럼 취급 | 항상 거부 |

0.17.0부터 Hive는 다른 제공자를 쓰기 직전마다 세 가지를 차례로 확인: `hive setup`의 `user-providers`
질문에서 그 제공자를 골랐는지, 지금 앱에서 그 제공자로 가는 확인된 다리(연결 수단)가 있는지, 그 다리의
상태 확인이 통과했는지. 하나라도 실패하면 같은 제공자의 새 세션으로 이어 가고 한 줄로 알림. 이 이유의
작업 정지 없음. 한 앱 안에서는 그 앱 자체의 세션과 하위 에이전트만 사용.

<!-- provider-bridges:ko:start -->
| 방향 | 상태 | 이유 |
| --- | --- | --- |
| Claude Code → Codex | 확인 뒤 사용 | OpenAI 공식 플러그인 [codex-plugin-cc](https://github.com/openai/codex-plugin-cc)가 사용자 자신의 로그인으로 이 컴퓨터의 Codex CLI 실행. 상태 확인은 `/codex:setup` |
| Codex → Claude | 미확인, 사용 안 함 | 공식 수단을 찾지 못함. 제3자 플러그인은 위에서 보류한 `claude -p`를 실행 |
| Antigravity → Claude | 미확인, 사용 안 함 | Antigravity 모델 선택지의 Claude 모델은 문서로만 확인, 실제 시험 전 |
| Antigravity → Codex | 미확인, 사용 안 함 | 수단을 찾지 못함 |
| Claude Code → Antigravity | 사용 금지 | Hive의 Antigravity 자동 실행 금지 |
| Codex → Antigravity | 사용 금지 | Hive의 Antigravity 자동 실행 금지 |
<!-- provider-bridges:ko:end -->

## 지원 플랫폼

macOS(Apple Silicon·Intel), Linux(x86_64·arm64), Windows x86_64. 공개 시험 수용 범위: macOS Apple
Silicon·Linux x86_64·Windows x86_64. macOS Intel·Linux arm64는 후보 검증만. 실제 앱 갱신은 Windows 11
PC 1대에서 확인, Codex 실제 실행 미확인, Claude Code 구독 동작 미검증. macOS는 ad-hoc 서명, Windows는
SignPath Foundation 승인 전까지 서명 없음. 자세한 내용은 [코드 서명 정책](../guides/code-signing-policy.md) 참고.

## Hive 소유 범위

Hive는 Hive 표시 구간과 manifest에 적힌 파일만 변경, 지식은 Markdown·YAML·TOML 텍스트로 보관,
SQLite 색인은 다시 만들 수 있는 사본으로 취급. 소유 범위 밖: 모델 회사 자격 증명·모델 세션·다른 도구의 지침·
승인 없는 선택형 외부 Skill.

## 문서

- [문서 홈](../00-home.md) · [문서 색인](../01-index.md)
- [제품 개요](../overview/product.md) · [개발](../guides/development.md)

개발에는 Rust stable과 Python 3.13, Windows에서는 PowerShell 7 필요. push 전 `python scripts/dev-check.py pre-push` 실행.

## QA 기여자

| 이름 | GitHub | 확인한 플랫폼·영역 |
| --- | --- | --- |
| 안희준 | [No-Jyun](https://github.com/No-Jyun) | Windows x64 설치·설정 검증 |

## 라이선스

Apache-2.0. [LICENSE](../../LICENSE) 참고.
