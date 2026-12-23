# OV170 test.14 게시와 이 PC 확인

- 기준일: 2026-12-07, 실행 장소: local(Windows 11, Claude Code), 대상: `0.17.0-test.14`
- 포함: [정식판 전 수정](../../plans/active/0.17.0-prerelease-fixes.md) OV170-078–083, OV170-077 S12–S19 병합분, OV170-005·026. 시험 의도 PR #210, 영수증 PR #211

## 게시 전 실제 PC 시험

- 실제 설치 백업: `~/hive-backups/2026-12-07-pre-candidate-0.17.0-test.14/`. 복사본 파일 수 일치(config 50, install 4, knowledge 870, marketplaces 319, state 3)
- 후보 run `47765125954` 성공. Windows·묶음 꾸러미를 이 PC 전역에 `npm i -g`로 설치
- 영수증 `docs/releases/local-client/0.17.0-test.14.json`: 제품 지문 `sha256:ca665248…7915`, 새 설치·Claude·Codex·Antigravity·test.13에서 갱신 통과(격리 사용자 폴더), 감시기 test.14 실행 확인
- Claude 세션: 미확인. 이 에이전트 세션에서 새 Claude Code 세션을 열 수 없어서. 설치 뒤 상위 세션이 확인
- 영수증 키 결함: `qualify-real-host-clients.py`가 미확인 Claude 세션을 `note`로 쓰지만 관문은 `reason`을 요구. 영수증의 키만 바꿈(후속: 스크립트 수정)

## 실제 설치 갱신

- 후보 설치 뒤 `hive update --channel test --non-interactive --confirm`: 실패, 종료 5(`hive.update-failed`). steps: core unchanged, harness·monitor unverified, settings incomplete
- 원인: `agy plugin install <Hive 플러그인 폴더>`가 `~/.gemini/config/plugins/aigent-hive`를 옆으로 옮기는 단계에서 Windows "Access is denied". Antigravity 앱이 열려 있어 폴더를 잡고 있음(`Antigravity.exe` 실행 중). 사용자 앱이라 그대로 둠
- 남은 일: 사용자가 Antigravity를 닫은 뒤 `hive update --channel test` 다시 실행, 옛 `.gemini/config/skills` 사본 정리 확인(OV170-083)
- 후속 제안: 이 거부를 "Antigravity를 닫고 다시 실행" 안내로 분류(지금은 `reason=unclassified`)
- 별개 관찰: 개발 빌드 실행 파일로 `hive update`를 돌리면 "outside a supported install layout"으로 바로 거부, 바뀐 것 없음

## 공개

- 첫 게시 run `47772467332` 실패: 게시는 후보의 커밋을 꺼내는데, 그 커밋(`9239f574`)에 영수증이 없음. npm 변경 없음
- 영수증이 들어간 develop에서 후보 다시 빌드: run `47772785395` 성공(`1736152a`, 제품 지문 동일)
- 두 번째 게시 run `47775977614` 실패(종료 6): 꾸러미 6개는 올라갔지만 `@aigent-hive/darwin-arm64`의 `test` 꼬리표가 약 1분 안에 보이지 않음(test.13과 같은 지연)
- 6개가 모두 보인 뒤 복구 run `47777609937` 성공(`recover_published_packages=true`)
- GitHub 시험판 `v0.17.0-test.14`(`1736152a`), npm `test: 0.17.0-test.14`, `latest: 0.16.1`
- 공개 수용 run `47778149780`: Linux musl x64·Windows x64·macOS arm64 모두 통과
- 이 PC 설치: `npm i -g aigent-hive@0.17.0-test.14` 성공, `hive --version`은 `v0.17.0-test #14`, `hive doctor` 정상

## 순서에서 배운 것

- 게시 통과 조건: 후보 커밋 안의 영수증. 순서: 의도 병합 → 후보 빌드 → 그 꾸러미 설치·영수증 → 영수증 병합 → 후보 다시 빌드 → 게시. 문서만 바뀌므로 제품 지문 동일

## 미확인 범위

- 이 PC 실제 설치의 `hive update` 완료(Antigravity 닫은 뒤)
- 새로 연 Claude Code 세션의 Skill·훅 표시, Codex·Antigravity 실제 목록 개수, Codex 훅 실행과 안내 표시, 실제 잠자기, 날짜 폴더 이름, CRLF 저장소의 `project sync`: 상위 세션의 이 PC 재확인으로 넘김
- macOS 실제 PC(공개 수용의 macOS arm64 실행만 통과)
