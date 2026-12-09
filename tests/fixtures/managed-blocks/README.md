# 공개 실행 파일이 쓴 Hive 사용자 지침 블록

- 생성기 1: 정식판 `v0.16.1` Windows x64 실행 파일(`aigent-hive-0.16.1-x86_64-pc-windows-msvc.zip`), SHA-256 `e0d30ed9333744827ab3f00352c9f53914500d47f1db4c0c71e043b96555d3c8`
- 생성기 2: 시험판 `v0.17.0-test.14` Windows x64 실행 파일(`aigent-hive-0.17.0-x86_64-pc-windows-msvc.zip`), SHA-256 `fbb8c1660cc824232dc2f29d181baffbb13a450d7c7654ebdcf273b42f9c643a`
- 만든 방법: 빈 시험용 사용자 폴더에 각 실행 파일로 `hive install --scope user`(Codex·Claude)와 `hive setup --scope user`를 실행. 한국어 안내·Markdown 위키 켬·두 호스트 선택. 호스트 등록만 그 판의 시험 대역 사용
- 파일: `<판>-claude.md`는 `~/.claude/CLAUDE.md`, `<판>-codex.md`는 `~/.codex/AGENTS.md`. 실행 파일이 쓴 바이트를 그대로 두고 앞뒤에 사용자 글(CRLF 줄과 줄바꿈 없는 끝)을 덧붙임
- 두 판 모두 블록 안 `hive knowledge remember` 명령에 `--scope`가 없음. 업데이트가 블록 안 명령에 `--scope`를 넣고 블록 밖 바이트는 그대로 두는지 확인하는 데 사용
- 사용처: `crates/hive-cli/src/user_install.rs`의 `released_guidance_gains_scoped_remember_and_keeps_outside_bytes`, U2 `ScopedRememberAfterUpdate`
- `.gitattributes`의 `-text`로 줄바꿈 변환을 막음. 내용을 고치지 말고, 새 판이 필요하면 같은 방법으로 새 파일을 추가
