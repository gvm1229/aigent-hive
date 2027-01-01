# Aigent Hive

[English](https://github.com/gvm1229/aigent-hive/blob/develop/README.md) | **한국어**

Claude Code, Codex, Antigravity에서 함께 쓰는 작은 도구입니다. 에이전트가 지시를 잊거나, 하던 일을 놓치거나, 선택 앞에서 멈추는 일을 줄여 줍니다.

**언제든 앱을 바꿔도 됩니다.** Hive는 각 앱의 기능을 활용하지만 어느 앱에도 의존하지 않습니다. 취향, 지시, 작업은 Hive에 있으므로 다른 앱을 열어도 그대로이고, 따로 옮길 것이 없습니다.

> Hive는 0.17.0에서 처음부터 다시 만들었습니다. 새 버전은 아직 번호 테스트만 있습니다. npm에서 그냥 설치하면 나오는 0.16.1은 옛 코드입니다.

## 하는 일

- **지시를 기억합니다.** 지시를 프로젝트별로 저장하고, 세 앱의 새 세션마다 다시 보여 줍니다.
- **작업을 정리합니다.** 시작할 수 있는 일, 기다리는 일, 끝난 일을 Hive가 계산해 에이전트에게 알려 줍니다.
- **너무 이른 종료를 붙잡습니다.** 끝나지 않은 일이 있는데 멈추려는 에이전트에게 한 번 알려 줍니다.
- **중요한 것을 기억합니다.** 나와 내 프로젝트에 관한 지식을 출처, 링크, 주제별 페이지가 있는 일반 Markdown 파일로 저장합니다. 어느 앱에서든 에이전트가 찾아 씁니다. 개인정보는 따로 보관하고, 허락 없이 정리하지 않습니다. 원하면 내 노트 폴더도 연결할 수 있으며, Hive는 읽기만 합니다.
- **질문을 모읍니다.** 에이전트는 질문을 쌓아 두고 나머지 일을 계속합니다.
- **여러 세션을 이끕니다.** 동시에 할 작업 수를 정할 수 있고, 구독 사용량도 보여 줍니다.

## 테스트 버전 써 보기

Node.js 18 이상과 세 앱 중 하나가 필요합니다.

```sh
npm install -g aigent-hive@test
hive install
hive setup
```

`hive install`은 설치된 앱에 훅과 스킬을 넣고 마지막에 점검합니다. `hive setup`은 원하는 작업 방식을 한 페이지에서 묻습니다. 무엇이든 건너뛸 수 있고, 나중에 에이전트에게 말해서 바꿔도 됩니다. Codex에서는 설치한 뒤, 그리고 훅이 바뀌는 업데이트를 한 뒤마다 `/hooks`로 Hive 훅을 승인해야 합니다. 승인하기 전에는 Codex가 훅을 무시합니다. Codex의 샌드박스는 에이전트가 Hive에 저장하는 것도 막습니다. 허용할 폴더 하나를 점검 결과가 알려 줍니다. Hive를 업데이트하거나 Node 버전을 바꾼 뒤에는 `hive install`을 다시 실행하세요.

옛 Hive를 쓰고 있었다면 에이전트에게 `hive-migrate` 스킬을 써 달라고 하세요. 옛 파일은 지우지 않고 백업 폴더로 옮깁니다.

그만 쓰려면 `hive uninstall`을 실행한 뒤 `npm uninstall -g aigent-hive`를 실행하세요. 데이터는 `~/.hive`에 남습니다.

## 한계

- 클라우드 세션에서는 작동하지 않습니다.
- Claude 사용량은 터미널 세션에서만 알 수 있습니다. Antigravity 사용량은 아직 알 수 없습니다.
- 내 컴퓨터의 앱별 한계는 `hive doctor`가 알려 줍니다.

## 개인정보

Hive는 내 컴퓨터에서만 실행되고 아무것도 밖으로 보내지 않습니다. 사용 기록도, 오류 보고도 보내지 않습니다. API 키를 묻지 않고 로그인 토큰을 읽지 않습니다. 지시, 작업, 지식은 `~/.hive`에 일반 파일로 저장됩니다. 한도 때문에 세션이 끊겨도 다른 앱이 이어받을 수 있도록, 프로젝트마다 마지막 메시지 5개를 이 컴퓨터에만 일주일 동안 보관합니다. `hive recent`로 보고 `hive recent --forget`으로 지울 수 있습니다.

## 더 보기

- [Hive의 목적과 절대 하지 않는 일](https://github.com/gvm1229/aigent-hive/blob/develop/docs/principles.md) (영어)
- [계획](https://github.com/gvm1229/aigent-hive/blob/develop/docs/plans/active/rewrite-from-scratch.md)(영어)과 [진행 상황](https://github.com/gvm1229/aigent-hive/milestones)
- 옛 코드: `legacy` 브랜치(동결)

[Apache-2.0](LICENSE) 라이선스입니다. 내가 만든 파일은 그대로 내 것입니다.

스킬 세 개는 다른 프로젝트를 바탕으로 만들었고, 원문과 라이선스를 그대로 담고 있습니다: [im-not-ai](https://github.com/epoko77-ai/im-not-ai), [oh-my-claudecode](https://github.com/Yeachan-Heo/oh-my-claudecode), [hallmark](https://github.com/nutlope/hallmark), [Anthropic skills](https://github.com/anthropics/skills), [impeccable](https://github.com/pbakaus/impeccable).
