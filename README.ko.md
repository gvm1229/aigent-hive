# Aigent Hive

[English](https://github.com/gvm1229/aigent-hive/blob/develop/README.md) | **한국어**

Claude Code, Codex, Antigravity에서 함께 쓰는 작은 도구입니다. 에이전트가 지침을 잊거나, 하던 일을 놓치거나, 선택 앞에서 멈추는 일을 줄여 줍니다.

**언제든 앱을 바꿔도 됩니다.** Hive는 각 앱의 기능을 활용하지만 어느 앱에도 의존하지 않습니다. 취향, 지침, 작업은 Hive에 있으므로 다른 앱을 열어도 그대로이고, 따로 옮길 것이 없습니다.

> Hive는 0.17.0에서 처음부터 다시 만들었습니다. 새 버전은 아직 번호 테스트만 있습니다. npm에서 그냥 설치하면 나오는 0.16.1은 옛 코드입니다.

## 하는 일

- **지침을 기억합니다.** 지침을 프로젝트별로 저장하고, 세 앱의 새 세션마다 다시 보여 줍니다.
- **작업을 정리합니다.** 시작할 수 있는 일, 기다리는 일, 끝난 일을 Hive가 계산해 에이전트에게 알려 줍니다.
- **너무 이른 종료를 붙잡습니다.** 끝나지 않은 일이 있는데 멈추려는 에이전트에게 한 번 알려 줍니다.
- **중요한 것을 기억합니다.** 나와 내 프로젝트에 관한 지식을 출처, 링크, 주제별 페이지가 있는 일반 Markdown 파일로 저장합니다. 어느 앱에서든 에이전트가 찾아 씁니다. 개인정보는 따로 보관하고, 허락 없이 정리하지 않습니다. 원하면 내 노트 폴더도 연결할 수 있으며, Hive는 읽기만 합니다.
- **질문을 모읍니다.** 에이전트는 질문을 쌓아 두고 나머지 일을 계속합니다. 내 Discord 채널과 봇을 연결하면 거기서 클릭 한 번으로 답할 수 있습니다.
- **여러 세션을 이끕니다.** 동시에 할 작업 수를 정할 수 있습니다. 구독별 사용량을 보여 주고, 한도 때문에 세션이 끊기면 다른 앱이 이어받게 합니다.
- **파일을 지킵니다.** `.env`나 보호한 파일, 커밋하지 않은 작업을 없애는 명령을 막습니다. 앱의 모든 권한을 열어 둔 상태에서도 막습니다. 그래도 사라진 것이 있으면 에이전트가 멈출 때 알립니다.
- **커밋에 AI 표시를 넣지 못하게 합니다.** 에이전트는 "Co-Authored-By: Claude" 같은 줄을 넣을 수 없습니다. 허용하려면 `hive settings ai-attribution true`를 실행하세요.
- **무엇이 실행됐는지 알려 줍니다.** Hive의 기능 열 가지에는 이름이 있습니다. 예를 들어 Hades는 지우기와 지키기를 맡습니다. 이름으로 부를 수 있고, 무엇을 왜 했는지 스스로 알려 줍니다.
- **스킬을 함께 줍니다.** 멈추지 않고 일하기, 세션 마무리, 문제마다 커밋 하나, 조사, 자연스러운 한국어, AI 티 걷어 내기, 디자인을 도와줍니다.
- **여러 컴퓨터를 맞춥니다.** 원하면 내 비공개 Git 저장소로 맞출 수 있습니다.

## 테스트 버전 써 보기

Node.js 18 이상과 세 앱 중 하나가 필요합니다.

```sh
npm install -g aigent-hive@test
hive install
hive setup
```

`hive install`은 설치된 앱에 훅과 스킬을 넣고 마지막에 점검합니다. `hive setup`은 원하는 작업 방식을 한 페이지에서 묻습니다. 무엇이든 건너뛸 수 있고, 나중에 에이전트에게 말해서 바꿔도 됩니다. Codex에서는 설치한 뒤, 그리고 훅이 바뀌는 업데이트를 한 뒤마다 `/hooks`로 Hive 훅을 승인해야 합니다. 승인하기 전에는 Codex가 훅을 무시합니다. Codex의 샌드박스는 에이전트가 Hive에 저장하는 것도 막습니다. 허용할 폴더 하나를 점검 결과가 알려 줍니다. 나중에는 `hive update`로 새 버전을 설치합니다. 새 버전이 나왔는지는 Hive가 하루에 한 번 확인해 알려 줍니다.

옛 Hive를 쓰고 있었다면 에이전트에게 `hive-migrate` 스킬을 써 달라고 하세요. 옛 파일은 지우지 않고 백업 폴더로 옮깁니다. 프로젝트에 남은 옛 Hive 파일은 `hive clean 프로젝트`로 걷어 냅니다.

그만 쓰려면 `hive uninstall`을 실행한 뒤 `npm uninstall -g aigent-hive`를 실행하세요. 데이터는 `~/.hive`에, 백업은 `~/hive-backups`에 남습니다.

## 한계

- Windows의 Claude Code 데스크톱 앱, 그리고 모든 권한을 연 Codex에서 실제로 작동하는 것을 확인했습니다. macOS와 Linux는 자동 시험만 거쳤습니다.
- 클라우드 세션에서는 작동하지 않습니다.
- 모든 명령을 미리 알아볼 수는 없어서, Hive가 막지 못하고 파일이 사라질 수도 있습니다. 그때는 바로 알리고, 보호한 파일은 되돌립니다.
- 사용량은 앱이 알려 주는 만큼만 최신입니다. Claude는 세션이 열려 있을 때, Antigravity는 그 앱에서 일하거나 `hive usage`를 실행할 때 읽습니다.
- 내 컴퓨터의 앱별 한계는 `hive doctor`가 알려 줍니다.

## 개인정보

Hive는 내 컴퓨터에서 실행됩니다. 사용 기록도, 오류 보고도 보내지 않고, 따로 AI 모델을 부르지도 않습니다. AI 회사의 API 키를 묻지 않고 로그인 토큰을 읽지 않습니다. 지침, 작업, 지식은 `~/.hive`에 일반 파일로 저장됩니다.

인터넷은 다음 경우에만 씁니다.

- 하루에 한 번 npm에서 최신 버전을, GitHub에서 추천 모델 목록을 확인합니다. 나에 관한 것은 보내지 않으며 `hive settings update-check false`로 끌 수 있습니다.
- 저장소를 연결했다면 컴퓨터끼리 맞출 때 씁니다. 누구나 읽을 수 있는 저장소는 거절합니다. 기밀 지식은 끄지 않으면 함께 갑니다.
- Discord를 연결했다면 질문과 알림을 보냅니다. 개인정보나 기밀로 보이는 내용은 보내지 않고, 키는 이 컴퓨터에만 두고 화면에 내보이지 않습니다. Windows, macOS, 대부분의 Linux에 들어 있는 `curl`이 필요합니다.
- Antigravity에서 일하거나 `hive usage`를 실행하면 그 앱의 사용량 명령을 씁니다. 이 명령은 Google에 접속합니다.

한도 때문에 세션이 끊겨도 다른 앱이 이어받을 수 있도록, 프로젝트마다 마지막 메시지 5개를 이 컴퓨터에만 일주일 동안 보관합니다. `hive recent`로 보고 `hive recent --forget`으로 지울 수 있습니다.

## 더 보기

- [Hive의 목적과 절대 하지 않는 일](https://github.com/gvm1229/aigent-hive/blob/develop/docs/principles.md) (영어)
- [계획](https://github.com/gvm1229/aigent-hive/blob/develop/docs/plans/active/rewrite-from-scratch.md)(영어)과 [진행 상황](https://github.com/gvm1229/aigent-hive/milestones)
- [버전이 배포되는 과정](https://github.com/gvm1229/aigent-hive/blob/develop/docs/release.md)(영어)
- 옛 코드: `legacy` 브랜치(동결)

[Apache-2.0](LICENSE) 라이선스입니다. 내가 만든 파일은 그대로 내 것입니다.

스킬 세 개는 다른 프로젝트를 바탕으로 만들었고, 원문과 라이선스를 그대로 담고 있습니다: [im-not-ai](https://github.com/epoko77-ai/im-not-ai), [oh-my-claudecode](https://github.com/Yeachan-Heo/oh-my-claudecode), [hallmark](https://github.com/nutlope/hallmark), [Anthropic skills](https://github.com/anthropics/skills), [impeccable](https://github.com/pbakaus/impeccable).
