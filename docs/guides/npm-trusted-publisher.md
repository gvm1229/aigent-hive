# npm Trusted Publisher 연결

`aigent-hive`의 npm publication은 GitHub Actions OIDC Trusted Publishing만 사용.
`NPM_TOKEN`·개인 access token·로컬 `npm login` 사용 불필요

## 최초 연결

npm 계정 `gvm1229`로 로그인한 뒤 아래 여섯 package 각각에 같은 Trusted Publisher를 등록.

- `aigent-hive`
- `@aigent-hive/darwin-arm64`
- `@aigent-hive/darwin-x64`
- `@aigent-hive/linux-arm64`
- `@aigent-hive/linux-x64`
- `@aigent-hive/win32-x64`

각 package에서 `Settings` → `Trusted Publisher` → `GitHub Actions`를 열고 다음 값 입력.

- GitHub owner: `gvm1229`
- Repository: `aigent-hive`
- Workflow filename: `release-publish.yml`
- Environment: `release-publication`
- Allowed action: `npm publish`

저장 후 여섯 package가 모두 같은 workflow를 가리키는지 다시 확인. npm은 package마다
Trusted Publisher 설정 1개 제한: test·stable workflow 분리 금지

## 시험판 게시

`develop`의 성공한 `Release candidate` run ID를 사용해 GitHub Actions에서
`Publish npm distribution`을 수동 실행.

- `product_version`: 예: `0.9.0`
- `package_version`: 예: `0.9.0-test.6`
- `candidate_run_id`: 해당 `develop` candidate run ID
- `channel`: `test`

workflow는 candidate가 `develop`에서 성공했는지, package version이 시험판 형식인지,
artifact와 attestation이 해당 commit에 묶였는지 확인. 여섯 package를 npm `test` tag에 게시하고
prerelease·`v0.9.0-test.6` tag를 생성. `latest`는 게시 전후 값이 같아야 성공.

### 게시 순서와 등록 지연

- 순서: 플랫폼 패키지 5개 게시 → 5개의 채널 태그가 모두 보일 때까지 대기 → `aigent-hive` 게시 → 6개 확인
- 대기 한도: 두 번의 대기를 합해 20분. 정식판도 같은 순서
- 한도 초과: 늦은 패키지 이름을 표시하고 종료 6. 실패한 작업의 재실행은 `already exists`로 거부
- 복구: 늦은 패키지의 `npm view <package> dist-tags.<tag>`가 새 버전을 보인 뒤, 같은 입력에
  `recover_published_packages=true`를 더해 새로 실행. 게시된 파일이 후보와 다르면 거부

## 정식판 게시

`main`의 성공한 `Release candidate` run ID를 사용.

- `product_version`: 예: `0.9.0`
- `package_version`: `0.9.0`
- `candidate_run_id`: 해당 `main` candidate run ID
- `channel`: `stable`

workflow는 `main` candidate, stable 버전 형식, artifact·attestation·commit 일치를 확인한 뒤
여섯 package를 npm `latest`에 게시하고 normal Release·`v0.9.0` tag를 생성.

## 첫 성공 뒤 token 경로 차단

첫 test publication이 성공한 뒤 npm의 각 package `Publishing access`에서
`Require two-factor authentication and disallow tokens`를 활성화. 그 다음 GitHub repository의
`NPM_TOKEN` secret 삭제 뒤 OIDC Trusted Publishing 유지, token publication 차단

공식 설정 화면·제약 조건: <https://docs.npmjs.com/trusted-publishers/>.
