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
