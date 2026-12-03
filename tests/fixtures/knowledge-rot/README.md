# 기억 부패 벤치마크 고정 자료

OV170-076 S1의 고정 자료. 실행기는 `scripts/benchmark-knowledge-rot.py`, 설계는 [`docs/research/overhaul/OV170-076.md`](../../../docs/research/overhaul/OV170-076.md) 6절.

- 모든 사실은 가상의 노트 앱 "Lumen"에 관한 지어낸 내용. 실제 사용자 저장소의 claim을 복사하지 않음
- 자료 지문: `sha256:258c727201fd81aa512920ee91cd0ccde28613ca5956b4f598a998ac3938196d`
- 지문 범위: `events.jsonl`, `queries.jsonl`, `project/` 아래 모든 파일(경로와 내용, 줄 끝 CRLF는 LF로 바꿔 계산). 이 README는 제외
- 자료를 고치면 `python scripts/benchmark-knowledge-rot.py --check-fixtures`가 새 지문을 알려 줌. 이 README의 지문도 함께 갱신

## 파일

- `events.jsonl`: 시간순 기록 사건 268건. 한 줄에 사건 1건
- `queries.jsonl`: 질문 100개와 정답표. 조정용(dev) 50개, 보류용(holdout) 50개
- `project/`: 죽은 참조 판정용 가짜 프로젝트. 살아 있는 참조가 가리키는 파일만 존재

## 사건 구성

| 묶음(`group`) | 건수 | 내용 |
| --- | --- | --- |
| `clean` | 120 | 서로 겹치지 않는 현재 사실. 살아 있는 참조 20건 포함 |
| `superseded-pair` | 30쌍(60건) | 옛 사실(`pNN-old`)과 그것을 뒤집는 새 사실(`pNN-new`), 같은 claim key |
| `near-duplicate` | 15묶음×3 | 표현만 다른 같은 사실(`dNN-a`·`-b`·`-c`), claim key는 서로 다름 |
| `dangling` | 20 | 가짜 프로젝트에 없는 경로, 없는 `hive` 명령·옵션을 가리키는 사실 |
| `expired` | 10 | 끝 시각(`expires_at`)이 지난 한시적 지시 |
| `subject-cluster` | 13 | 한 주제(`writing/announcements`)에 모인 사실. 훅 묶음 동반 측정용 |

## 사건 항목

- `seq`·`at`: 기록 순서와 가상의 기록 시각. 엄격한 오름차순
- `event_id`·`claim_key`·`kind`·`subject`·`fact`: 기록할 사실 한 건
- `labels`: 표지 목록
  - `current`: 현재 참
  - `stale-superseded`: 새 사실로 바뀐 옛 사실
  - `stale-expired`: 끝 시각이 지난 한시적 지시
  - `dangling`: 없는 대상을 가리키는 사실
  - `duplicate:<묶음>`: 유사 중복 묶음의 구성원
  - `contradicts:<상대>`: 서로 반대인 상대 사건. 항상 양방향
- `replaces`: 새 사실이 뒤집는 옛 사건
- `strict_supersede`: 경로 A에서 엄격 요청 JSON으로 대체를 선언하는 10쌍(`p03`부터 3쌍 간격)
- `refs`: 참조 대상(`path`·`hive-command`·`hive-option`)과 상태(`live`·`dangling`). 경로 상태는 `--check-fixtures`가 `project/`로 검증. 명령·옵션 상태는 경로 C(S8) 채점용이며 이 단계에서는 검증하지 않음
- `expires_at`: 한시적 지시의 끝 시각. 모두 기록 3일 뒤

## 질문 항목

- `split`: 분류마다 언어(한국어·영어)별로 번갈아 `dev`·`holdout`. 분류·언어마다 두 분할의 수 차이는 1 이하이며 `--check-fixtures`가 검사. 언어는 `long`에 한글이 있으면 한국어. 임계값 조정은 `dev`로만, 보고는 `holdout`으로
- `category`: `superseded` 20, `duplicate` 12, `dangling` 10, `expired` 6, `clean` 20, `no-answer` 12, `inflected` 12, `synonym` 8. 뒤의 두 분류는 2026-12-04 추가(결정 13·14)
- `short`: 명시적 조회(`hive knowledge retrieve --query`)용 짧은 질의
- `long`: 훅(`hive knowledge prompt-context`)에 넣는 실제 요청 같은 긴 문장
- `gold`: 정답 사건. `duplicate`는 묶음 3건 전체이며 묶음 단위로 채점. `no-answer`는 빈 목록
- `stale`: 그 질문에서 낡은 사실로 세는 사건(S(q))
- `contradiction_pairs`: 함께 나오면 모순으로 세는 사건 쌍
- `form`: `clean`은 `same-language` 또는 `cross-language`(한영 교차). `inflected`는 조사·어미가 붙은 한국어 질의, `synonym`은 정답 사실과 낱말이 다른 동의어·외래어·한영 질의. 그 밖의 질문은 결과에서 `base`. 결과 JSON에 `by_form` 대표 지표 기록

## 채점 규칙

- 반환 항목은 claim ID로 사건에 대응. 같은 claim이 여러 번 나오면 첫 번째만 셈. 대응하지 않는 항목은 `unmapped_returns`로 따로 셈
- 낡은 사실 적중률은 질문별 `stale` 목록 기준. 낡은 사실 비중은 전체 반환 중 `stale-*`·`dangling` 표지 건의 비율
- 중복률 = (반환 건수 − 서로 다른 단위 수) ÷ 반환 건수. 단위는 유사 중복 묶음 1개 또는 단독 사실 1건. 모든 질문을 합산
- 주입 정밀도는 무엇이든 반환한 질문의 평균이며 `no-answer` 질문도 포함
- 결과 JSON은 분할별 수치와 함께 두 분할을 합친 분류별(`by_category`)·언어별(`by_language`) 대표 지표를 기록
- 답 없는 질문 주입률의 정의(계획 6.6)는 훅 주입. 명시적 조회의 값은 참고 값이며 결과의 `reference_metrics`와 표의 `ref`로 구분
- 명시적 조회는 `--top-k 5`여도 주제 묶음 동반으로 5건을 넘게 반환할 수 있음. test.11 기준선의 최대 20건은 `writing/announcements` 묶음 13건이 함께 나온 결과
- 미출시 브랜치 빌드를 후보로 잴 때는 `--candidate-commit <커밋>`으로 원본 커밋을 기록(`binaries.candidate.commit`, `unreleased_build: true`). 이런 빌드의 `--version`은 아직 없는 시험판 번호를 표시
- 결과 파일은 질문별 행과 claim 대응표를 한 줄씩 기록해 크기를 줄임. 선택 항목 추가와 줄 배치 변경은 채점 규칙 변경이 아니므로 `SCHEMA_VERSION` 유지
- 결과 JSON의 `runner_digest`는 실행기 파일 지문(줄 끝 LF 기준). 채점 규칙이나 결과 형식을 바꾸면 실행기의 `SCHEMA_VERSION`을 올림. 지문이나 `schema_version`이 다른 결과끼리는 같은 자로 비교했다고 볼 수 없음
- 폐기 표시(S10)의 "이전(틀림)" 줄 채점은 그 출력 형식이 생기는 단계에서 추가
