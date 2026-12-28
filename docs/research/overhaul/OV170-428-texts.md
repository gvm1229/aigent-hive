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

되돌리기의 미리 보기(`--different`, `--confirm yes` 전):

```text
`{folder}`를 `{name}`과 다른 프로젝트로 나눕니다. 새 이름은 `{new}`입니다. 이 컴퓨터에서 적은 지식 {m}개만 가져가고, 다른 컴퓨터에서 온 {r}개는 지우지 않고 따로 보관합니다. 다른 컴퓨터에서는 이 컴퓨터가 적은 지식이 빠지고, 이 컴퓨터가 바꾸거나 잊은 지식 {e}개가 되살아납니다.
This separates `{folder}` from `{name}` as a different project named `{new}`. It takes along only the {m} pieces written on this computer. The {r} pieces from other computers are kept aside, not deleted. The other computers lose what this computer wrote, and get back the {e} pieces it replaced or forgot.
```

되돌리기의 결과:

```text
나눴습니다. `{folder}`의 지식은 이제 `{new}`에 있습니다. 잘못 나눴다면 `{command}`로 되돌리세요.
Done. The knowledge of `{folder}` is now in `{new}`. If this was a mistake, undo it with `{command}`.
```

수첩이 도중에 새로 시작된 폴더의 추가 줄:

```text
{date} 전에 이 컴퓨터가 적은 지식은 구분할 수 없습니다. 그때 여기에 있던 지식은 모두 가져갑니다.
Hive cannot tell what this computer wrote before {date}. Everything that was here then goes along.
```

떠난 것을 받은 컴퓨터의 안내(한 번):

```text
다른 컴퓨터가 `{name}`에서 다른 프로젝트를 나눴습니다. 그 프로젝트의 지식 {r}개를 여기에서 빼고 따로 보관했습니다. 이 컴퓨터의 `{folder}`도 그 프로젝트라면 `{command}`를 실행하세요.
Another computer separated a different project from `{name}`. Its {r} pieces of knowledge were taken out here and kept aside. If `{folder}` on this computer is that project too, run `{command}`.
```

정말 지우기의 미리 보기(`--confirm yes` 전):

```text
이 지식을 모든 컴퓨터와 클라우드에서 원문까지 지웁니다. 똑같은 글 {n}개도 함께 지우며, 되돌릴 수 없습니다. 꺼져 있는 컴퓨터에서는 다음에 켤 때 지웁니다. 직접 만든 백업과 내보내기 파일, 클라우드 회사의 백업에는 남을 수 있습니다. 비밀번호나 key였다면 지금 새것으로 바꾸세요. 더 쓰지 않기만 하면 된다면 잊기를 고르세요.
This deletes the text on every computer and in the cloud, together with {n} exact copies. It cannot be undone. A computer that is off deletes it the next time it syncs. Backups and export files you made, and backups of the cloud service, can still hold it. If it was a password or a key, replace it now. If you only want to stop using it, forget it instead.
```

정말 지우기의 결과(연결되어 있을 때 / 아직 보내지 못했을 때):

```text
이 컴퓨터와 클라우드에서 지웠습니다. 다른 컴퓨터는 다음 동기화 때 지웁니다.
Deleted here and in the cloud. Your other computers delete it with their next sync.
이 컴퓨터에서 지웠습니다. 클라우드에는 아직 남아 있으며, 다음 동기화 때 지웁니다.
Deleted here. The cloud still has it. Hive deletes it there with the next sync.
```

## P4

첫 안내(`hive.cloud-projects-are-shared`, 한 번. 다음 동기화부터 전송):

```text
이제 프로젝트 지식도 클라우드로 보냅니다. 다음 동기화부터 이름이 같은 프로젝트의 지식을 연결된 컴퓨터끼리 함께 씁니다. 보내는 것은 지식 {p}개와 프로젝트 이름입니다. 기밀로 표시한 {c}개, 이 컴퓨터에만 두기로 한 {k}개, 문서는 보내지 않습니다. 먼저 모든 컴퓨터의 Hive를 갱신하세요. 옛 버전은 전역 지식의 동기화도 멈춥니다. 원하지 않으면 `{command}`를 실행하세요.
Hive now sends project knowledge to the cloud too. From the next sync, your connected computers share the knowledge of projects with the same name. It sends {p} pieces and the project names. It does not send the {c} pieces marked confidential, the {k} you keep only here, or documents. Update Hive on every computer first: older versions also stop syncing global knowledge. If you do not want this, run `{command}`.
```

연결 확인 화면의 줄(새 연결. 지금의 "올릴 지식"과 "올리지 않는 지식"을 대신함):

```text
- 올릴 지식: 전역 {n}개(기밀 표시 {g}개 포함), 프로젝트 {p}개와 프로젝트 이름. 이름이 같은 프로젝트의 지식은 연결된 컴퓨터끼리 함께 씀
- Knowledge to send: {n} global (including {g} marked confidential), {p} from projects and the project names. Projects with the same name share their knowledge on your connected computers
- 올리지 않는 지식: 기밀로 표시한 프로젝트 지식 {c}개, 이 컴퓨터에만 두기로 한 {k}개, 문서
- Knowledge that stays here: {c} project pieces marked confidential, {k} you keep only here, and documents
```

끄기의 결과:

```text
프로젝트 지식을 더는 보내거나 받지 않습니다. 이미 보낸 지식은 클라우드와 다른 컴퓨터에 그대로 남습니다.
Hive no longer sends or receives project knowledge. What it sent already stays in the cloud and on your other computers.
```

처음 이은 안내(폴더마다 한 번):

```text
`{folder}`를 다른 컴퓨터의 `{name}`과 이었습니다. 받은 지식 {r}개, 보낸 지식 {s}개. 다른 프로젝트라면 `{command}`로 되돌리세요.
`{folder}` is now linked with `{name}` on your other computers. Received {r}, sent {s}. If it is a different project, undo this with `{command}`.
```

저장소가 분명히 다를 때의 질문(`hive.cloud-same-name-question`):

```text
클라우드에 이름이 같은 `{name}`이 있지만 저장소가 다릅니다(첫 커밋이 서로 다름). 이 컴퓨터의 `{folder}`와 같은 프로젝트인가요? 답하기 전에는 이 폴더의 지식을 보내거나 받지 않습니다. 그쪽의 지식은 {n}개이고, 예를 들면 다음과 같습니다.
The cloud already has a project named `{name}`, but from a different repository (the first commits differ). Is it the same project as `{folder}` on this computer? Until you answer, Hive sends and receives nothing for this folder. That project has {n} pieces of knowledge, for example:
다른 프로젝트(권장): `{new}`라는 이름으로 따로 쓰기 / 같은 프로젝트: 지식을 함께 쓰기
A different project (recommended): use it separately as `{new}` / The same project: share the knowledge
```

한 컴퓨터에 이름이 같은 폴더가 둘일 때(한 번):

```text
`{folder}`와 `{other}`의 이름이 모두 `{name}`입니다. 클라우드에는 `{other}`만 이었고, `{folder}`의 지식은 이 컴퓨터에만 있습니다. 함께 쓰려면 `{command}`로 다른 이름을 정하세요.
`{folder}` and `{other}` are both named `{name}`. Only `{other}` is linked with the cloud; the knowledge of `{folder}` stays on this computer. To share it, give it another name with `{command}`.
```

저장소는 같은데 이름이 다를 때(한 번):

```text
`{folder}`는 클라우드의 `{name}`과 같은 저장소로 보이지만 이름이 다릅니다. 지식을 함께 쓰려면 `{command}`를 실행하세요.
`{folder}` looks like the same repository as `{name}` in the cloud, but the names differ. To share the knowledge, run `{command}`.
```

이름 맞추기의 결과:

```text
이제 `{folder}`는 `{name}`의 지식을 함께 씁니다. 전에 쓰던 이름 `{old}`에 보낸 지식은 클라우드에 남아 있습니다.
`{folder}` now shares the knowledge of `{name}`. What it sent under its old name `{old}` stays in the cloud.
```

다른 답이 많을 때(`hive.cloud-many-answers-question`):

```text
이 컴퓨터와 클라우드가 서로 다르게 답하는 주제가 {d}개 있습니다. 어떻게 할까요? 고르지 않은 쪽도 지난 기록으로 남습니다.
This computer and the cloud have different answers for {d} topics. What should happen? The side you do not choose stays as history.
모두 클라우드 내용 쓰기 / 모두 이 컴퓨터 내용 쓰기 / 하나씩 고르기
Use the cloud's for all / Use this computer's for all / Choose one by one
```

항상 적용하는 규칙의 자리가 모자랄 때(한 번):

```text
항상 적용하기로 고정한 규칙이 {n}개라 최근 것 {k}개만 적용합니다. 나머지는 고정을 풀거나 하나로 합치세요.
{n} rules are pinned, so only the newest {k} apply. Unpin the others or combine them.
```

## P0 화면에 추가할 문구

P0이 든 첫 시험판을 공개하기 전에 연결 확인의 "올리지 않는 지식" 줄과 동기화 알림의 끝에 추가:

```text
Hive가 프로젝트를 알아보는 기능이 들어오면, 먼저 알린 뒤 기밀이 아닌 프로젝트 지식도 보냅니다.
Once Hive can tell projects apart, it also sends project knowledge that is not confidential, after telling you first.
```

## P1에 추가할 문구

`keep-here --answer no`의 결과(프로젝트 지식):

```text
표시를 풀었습니다. 프로젝트 지식은 아직 클라우드로 보내지 않습니다.
The mark is removed. Hive does not send project knowledge to the cloud yet.
```
