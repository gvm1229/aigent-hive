# OV170-428 화면 문구 초안

- 쓰임: [계획](../../plans/active/0.17.0-same-project.md)의 PR이 화면에 넣을 글. 블록마다 첫 줄 한국어, 둘째 줄 영어
- 중괄호는 바뀌는 값. 명령은 지금처럼 `job.command`로 만들어 표시
- 문체: 제품 화면의 존댓말 유지. 이 파일의 해당 줄은 문체 검사의 정확한 예외로 등록하므로, 글을 고치면 예외도 함께 갱신

## P0

연결 확인, 새로 연결:

```text
- 올릴 지식: 전역 {n}개. 이 가운데 기밀 표시 {c}개도 함께 올림
- Knowledge to send: {n} global. This includes {c} marked confidential
```

연결 확인, 이미 쓰는 클라우드:

```text
- 이 컴퓨터의 지식: 전역 {n}개, 이 가운데 기밀 표시 {c}개. 어떻게 합칠지는 다음 질문에서 선택
- Knowledge on this computer: {n} global, {c} of them marked confidential. If there is any, the next question asks how to combine it
```

연결 확인, 다음 줄(개수가 1 이상일 때):

```text
- 올리지 않는 지식: 프로젝트 {p}개. 프로젝트 지식은 이 컴퓨터에만 보관하며 다른 컴퓨터에 보이지 않음. 클라우드에 백업되지도 않음
- Knowledge that stays here: {p} from projects. Project knowledge is kept only on this computer. Other computers do not see it, and the cloud holds no backup of it
```

동기화 알림(한 번):

```text
프로젝트 지식 {p}개는 이 컴퓨터에만 보관합니다. 클라우드로 함께 쓰는 것은 전역 지식뿐입니다. 전에 올라간 프로젝트 지식은 클라우드에 그대로 남지만 더는 갱신되지 않습니다.
{p} pieces of project knowledge stay only on this computer. Only global knowledge is shared through the cloud. Project knowledge sent earlier stays in the cloud but is no longer updated.
```

## P1

"이 컴퓨터에만" 질문의 추가 줄(이미 새 내용으로 바뀐 지식이 있을 때):

```text
- 이미 새 내용으로 바뀐 옛 지식 {n}개에도 같은 답을 적용합니다
- The same answer applies to {n} older pieces that newer ones already replaced
```

`keep-here --answer yes`의 결과:

```text
이 지식은 이제 이 컴퓨터에만 둡니다. 나중에 고쳐도 클라우드로 보내지 않고, 내보내기 파일에도 넣지 않습니다.
This knowledge now stays only on this computer. Hive does not send it to the cloud, also after you change it, and leaves it out of export files.
```

`keep-here --answer yes`의 거부(이미 클라우드에 있는 전역 지식):

```text
이 지식은 이미 다른 컴퓨터와 함께 쓰고 있어 이 컴퓨터에만 둘 수 없습니다. 어디에서도 쓰지 않으려면 잊기로 표시하세요.
Your other computers already use this knowledge, so it cannot stay only here. To stop using it everywhere, forget it.
```

`keep-here --answer no`의 결과:

```text
이 지식을 다음 동기화 때 클라우드로 보냅니다. 연결된 다른 컴퓨터에서도 보입니다.
Hive sends this knowledge to the cloud with the next sync. Your other connected computers will see it.
```

## P3

첫 질문(`hive.cloud-share-projects-question`):

```text
프로젝트 지식 {p}개도 클라우드로 보낼까요? 지금은 이 컴퓨터에만 있습니다. 보내면 다른 컴퓨터에서 같은 프로젝트를 열 때 함께 쓸 수 있습니다. 기밀로 표시한 {c}개와 프로젝트 폴더의 이름도 올라갑니다. 먼저 모든 컴퓨터의 Hive를 갱신하세요. 옛 버전은 전역 지식의 동기화도 멈춥니다.
Send {p} pieces of project knowledge to the cloud too? They are only on this computer now. Your other computers can then use them in the same project. This includes {c} marked confidential and the names of the project folders. Update Hive on every computer first: older versions also stop syncing global knowledge.
보내기 / 이 컴퓨터에만 두기(나중에 바꿀 수 있음)
Send them / Keep them only here (you can change this later)
```

같은 프로젝트 질문(`hive.cloud-same-project-question`):

```text
다른 컴퓨터에도 이름이 `{name}`인 프로젝트가 있습니다(지식 {n}개). 이 컴퓨터의 `{folder}`와 같은 프로젝트인가요? 같다고 답하면 두 컴퓨터가 지식을 함께 읽고 씁니다. 잘못 답하면 두 프로젝트의 지식이 섞이고, 나눈 뒤 직접 정리해야 합니다.
Another computer also has a project named `{name}` ({n} pieces of knowledge). Is it the same project as `{folder}` on this computer? If you say yes, both computers read and write the same knowledge. A wrong yes mixes two projects, and you would have to sort them out by hand after separating them.
같은 프로젝트 / 다른 프로젝트 / 나중에 정하기
The same project / A different project / Decide later
```

연결 결과:

```text
이제 `{folder}`의 지식을 다른 컴퓨터와 함께 씁니다. 받은 지식 {r}개, 보낸 지식 {s}개, 서로 다르게 적힌 주제 {d}개.
`{folder}` now shares its knowledge with your other computers. Received {r}, sent {s}, {d} topics have different answers.
```

함께 옮겨진 컴퓨터의 안내(한 번):

```text
다른 컴퓨터에서 `{name}`을 같은 프로젝트로 이어, 이 컴퓨터의 `{folder}`도 그 지식을 함께 씁니다. 다른 프로젝트라면 `{command}`로 나누세요.
Another computer linked `{name}` as the same project, so `{folder}` on this computer now shares that knowledge too. If it is a different project, separate it with `{command}`.
```

다른 답이 많을 때(`hive.cloud-many-answers-question`):

```text
두 컴퓨터가 서로 다르게 적은 주제가 {d}개 있습니다. 어떻게 할까요? 고르지 않은 쪽도 지난 기록으로 남습니다.
The two computers have different answers for {d} topics. What should happen? The side you do not choose stays as history.
모두 클라우드 내용 쓰기 / 모두 이 컴퓨터 내용 쓰기 / 하나씩 고르기
Use the cloud's for all / Use this computer's for all / Choose one by one
```

나누기 결과:

```text
`{folder}`를 나눴습니다. 두 컴퓨터의 지식은 모두 그대로 있고, 앞으로는 서로 보이지 않습니다. 함께 쓰는 동안 다른 컴퓨터에서 온 지식 {r}개가 여기에도 남아 있습니다. 필요 없는 것을 고르면 잊기로 표시합니다.
`{folder}` is separate now. Both computers keep everything they have, and later changes no longer meet. {r} pieces that came from another computer are still here. Choose the ones you do not need and Hive marks them as forgotten.
```
