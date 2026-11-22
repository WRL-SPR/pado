# Pado에 기여하기

> English: [below](#english).

고마워요! 이슈와 풀 리퀘스트 모두 환영해요. 한국어와 영어 모두 괜찮아요. 참여하는 모든 곳에서 [행동 강령](CODE_OF_CONDUCT.md)을 지켜 주세요.

## 시작하기 전에

- 버그와 기능 제안은 [이슈 템플릿](https://github.com/WRL-SPR/pado/issues/new/choose)으로 올려 주세요. 버그라면 Pado 버전, Windows 버전, 재현 단계, 충돌 보고서(있으면)를 붙여 주세요.
- **보안 문제는 공개 이슈에 올리지 말고** [SECURITY.md](SECURITY.md)를 따라 비공개로 알려 주세요.
- 큰 변경은 먼저 이슈에서 방향을 맞춰요. 진행 방향은 [ROADMAP.md](ROADMAP.md)에 있어요.
- 풀 리퀘스트를 열면 [템플릿](.github/pull_request_template.md)의 확인 항목을 채워 주세요. 화면이 바뀌면 전·후 스크린샷을 붙여요.
- 다른 제품(Zed, Cursor, VS Code 등)은 아이디어만 참고해요. GPL·AGPL이 아니더라도 다른 프로젝트의 코드를 옮겨 오려면 라이선스와 출처를 먼저 이슈에 적어 주세요.

## 서명 (DCO)

모든 커밋에는 [Developer Certificate of Origin](https://developercertificate.org/)에 동의한다는 서명이 있어야 해요. 내가 쓴 코드이거나 이 라이선스로 낼 권리가 있다는 뜻이에요.

```bash
git commit -s -m "고친 내용"
```

`-s`를 붙이면 커밋 메시지 끝에 `Signed-off-by: 이름 <이메일>`이 들어가요.

## 라이선스

- 기여는 저장소의 [MIT 라이선스](LICENSE)로 배포돼요.
- `brand/`(이름과 로고)는 기여를 받지 않아요.

## 빌드와 시험 (Windows)

필요한 것: Windows 10/11, Rust `stable-x86_64-pc-windows-msvc`와 MSVC 빌드 도구, Git, Node.js 20 이상. `npm run` 명령은 npm 패키지를 설치하지 않고 cargo를 불러요.

```powershell
npm run dev -- C:/path/to/project   # 네이티브 앱 실행
npm run test:native                 # 네이티브 앱 검사
$env:CARGO_TARGET_DIR = Join-Path $env:LOCALAPPDATA 'pado-native-target'
cargo +stable-x86_64-pc-windows-msvc test --release --workspace --no-fail-fast
```

- `crates/` 아래 크레이트는 루트 `Cargo.toml`의 workspace 하나로 함께 빌드돼요. lock은 루트 `Cargo.lock` 하나예요.
- Windows의 긴 경로 문제를 피하려고 빌드 결과는 짧은 경로에 둬요. `npm run` 명령은 `%LOCALAPPDATA%\pado-native-target`(또는 `PADO_NATIVE_TARGET`)에 빌드하고, cargo를 직접 부를 때는 위처럼 `CARGO_TARGET_DIR`을 정해요. 이 경로는 저장소 설정에 고정하지 않아요.
- **테스트는 사용자 데이터를 읽지 않아요.** 테스트 빌드의 데이터 폴더는 임시 폴더(`pado-native-test-data-<프로세스>`)라서, 내 설정(오프라인 모드, 고른 에이전트, 테마)이 테스트 결과를 바꾸지 않고 테스트가 내 데이터에 쓰지도 않아요. 새 테스트도 `cli::data_dir()`이나 자기만의 임시 폴더를 써 주세요. `LOCALAPPDATA`를 직접 읽지 마세요.
- 실제 모델·언어 서버·에이전트가 필요한 시험은 `#[ignore]`로 두고, 부르는 방법을 그 테스트의 주석에 적어요(`cargo test -- --ignored <이름>`).
- MSI는 WiX v5(`dotnet tool install --global wix --version 5.0.2`)로 만들어요: `powershell -ExecutionPolicy Bypass -File installer\build.ps1 -Exe <pado-native.exe>`.

## 개발 규칙

- 커밋 전에 `npm run test:native`와 저장소 루트의 `cargo test --release --workspace`가 통과해야 해요. CI가 같은 것을 Windows에서 돌려요.
- 새 경고를 남기지 마세요.
- **화면 글:** 쉬운 말로 써요. 화면에 보이는 글은 코드에 직접 쓰지 않고 `crates/pado-native/assets/i18n/ko.json`(원본)과 `en.json`에 같은 키로 함께 더해요. 테스트가 두 파일의 키와 자리 표시(`{name}`)가 맞는지 확인해요.
- **네트워크:** Pado가 여는 연결은 모두 `pado_core::net`의 관문을 먼저 거쳐요. 오프라인 모드에서 막히는지 테스트해 주세요. 텔레메트리나 Pado 자체 서버는 더하지 않아요.
- **저장:** 새로 디스크에 쌓는 것마다 한도와, 넘었을 때 무엇을 버리는지를 함께 정해요([ROADMAP.md](ROADMAP.md)의 "커지지 않는 저장").
- **의존성:** 허용적 라이선스(MIT, Apache-2.0, BSD, ISC, Zlib 등)만 써요. GPL·LGPL·AGPL·MPL 같은 카피레프트는 쓰지 않아요. 바꾼 뒤 `node scripts/third-party-notices.mjs`로 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)를 다시 만들어요.
- **문서:** 기능을 더하거나 바꾸면 [docs/features.md](docs/features.md)와 [CHANGELOG.md](CHANGELOG.md)의 `[Unreleased]`를 함께 고쳐요. 실제 창에서 확인한 것과 못 한 것은 [docs/native-editor.md](docs/native-editor.md)에 적어요.

## 릴리스 (관리자)

1. 루트 `Cargo.toml`의 `[workspace.package] version`을 올려요. 모든 크레이트, MSI, 업데이트 매니페스트가 이 값을 써요. MSI는 숫자 부분만(`1.0.0-rc.1` → `1.0.0`) 쓰고, 파일 이름에는 전체 버전이 들어가요.
2. `CHANGELOG.md`의 `[Unreleased]`를 새 버전 절로 옮겨요. 그 절의 앞부분이 자동 업데이트의 변경 요약이 돼요.
3. 태그 `vX.Y.Z`(또는 `vX.Y.Z-rc.N`)를 푸시하면 [release.yml](.github/workflows/release.yml)이 테스트, 서명, MSI, 매니페스트, 초안 릴리스를 만들어요. 서명은 [코드 서명 정책](docs/code-signing-policy.md), 매니페스트 키는 [docs/updates.md](docs/updates.md)를 따라요.

## Windows가 아닌 곳에서 확인하기

Pado는 Windows가 먼저예요. 크레이트마다 `rust-toolchain.toml`이 Windows 도구 사슬을 고정해서, Linux나 macOS에서는 `cargo +stable`로 불러야 해요. 한꺼번에 시험하려면 저장소 루트에서 `cargo +stable test --workspace`를 불러요.

- 창이 없는 크레이트는 그대로 시험할 수 있어요.
  - `crates/pado-core`: `cargo +stable test --lib`
  - `crates/pado-editor`: `cargo +stable test`
- 둘은 Windows 밖에서 실패해요. 고장이 아니에요.
  - `registry::keeps_secrets_in_credential_manager`: Windows 자격 증명 관리자가 필요해요.
  - `testrun::a_run_past_its_time_is_stopped`: Linux에서는 `sh`만 끝나고 그 아래 `sleep`이 출력을 붙잡아요.
- 몇몇 시험(`trial` 같은)은 POSIX 셸 명령을 써서 Windows가 아닌 곳에서만 돌아요.
- `crates/pado-native`는 Linux에서 타입 검사(`cargo check`)까지만 할 수 있어요. gpui가 쓰는 `xattr 0.2.3`이 최신 `libc`에서 `ENOATTR`를 찾지 못해 빌드가 멈춰요. 그 크레이트를 저장소 밖에 복사해 `ENOATTR`를 `libc::ENODATA`로 바꾼 뒤, 검사할 때만 덧대요.

  ```bash
  cargo +stable check --config 'patch.crates-io.xattr.path="/고친/xattr/경로"'
  ```

  이렇게 하면 `Cargo.lock`에 덧댄 기록이 남아요. 검사가 끝나면 루트에서 `git checkout -- Cargo.lock`으로 되돌려 주세요. 시험 실행 파일은 시스템 라이브러리가 없으면 링크되지 않아요. 창과 키 입력은 Windows에서 확인해요.

---

## English

Thanks for helping! Issues and pull requests are welcome, in Korean or English. Please follow the [Code of Conduct](CODE_OF_CONDUCT.md).

- **Before you start:** file bugs and ideas with the [issue templates](https://github.com/WRL-SPR/pado/issues/new/choose). Report security issues privately as described in [SECURITY.md](SECURITY.md). Discuss large changes in an issue first; see [ROADMAP.md](ROADMAP.md). Pado borrows ideas from other editors, never their code: if you want to bring in code from another project, name its license and source in an issue first.
- **License:** contributions are released under the repository's [MIT License](LICENSE); `brand/` (name and logo) takes no contributions.
- **Sign-off (DCO):** every commit needs a [Developer Certificate of Origin](https://developercertificate.org/) sign-off: `git commit -s`.
- **Build and test (Windows):** Windows 10/11, Rust `stable-x86_64-pc-windows-msvc` with the MSVC build tools, Git, Node.js 20+. Run `npm run dev -- C:/path/to/project`, `npm run test:native`, and `cargo +stable-x86_64-pc-windows-msvc test --release --workspace` (set `CARGO_TARGET_DIR` to a short path). CI runs the same on Windows.
- **Rules:** leave no new warnings. Put UI text in both `crates/pado-native/assets/i18n/ko.json` and `en.json` under the same key. Every connection Pado opens goes through `pado_core::net` and must be blocked in offline mode; no telemetry, no Pado server. Anything new written to disk gets a size limit. Use permissively licensed dependencies only (MIT, Apache-2.0, BSD, ISC, Zlib); no copyleft. After changing dependencies, regenerate [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) with `node scripts/third-party-notices.mjs`. Update [docs/features.md](docs/features.md) and the `[Unreleased]` part of [CHANGELOG.md](CHANGELOG.md) with user-facing changes.
- **Pull requests:** fill in the [template](.github/pull_request_template.md); add before/after screenshots for UI changes.
