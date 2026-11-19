# Pado에 기여하기

고마워요! 이슈와 풀 리퀘스트 모두 환영해요.

## 서명 (DCO)

모든 커밋에는 [Developer Certificate of Origin](https://developercertificate.org/)에 동의한다는 서명이 있어야 해요. 내가 쓴 코드이거나 이 라이선스로 낼 권리가 있다는 뜻이에요.

```bash
git commit -s -m "고친 내용"
```

`-s`를 붙이면 커밋 메시지 끝에 `Signed-off-by: 이름 <이메일>`이 들어가요.

## 라이선스

- 앱 본체에 낸 기여는 GPL-3.0-or-later로 배포돼요.
- `src/themes/`처럼 MIT 표시가 있는 폴더에 낸 기여는 MIT로 배포돼요.
- `brand/`(이름과 로고)는 기여를 받지 않아요.

나중에 외부 기여를 받기 시작할 때, 이중 라이선스가 필요해지면 CLA(기여자 라이선스 동의)를 추가로 받을 수 있어요. 그 전에 미리 알릴게요.

## 개발 규칙

- 화면 글은 한국어로, 쉬운 말로 써요.
- 새 의존성은 GPL-3.0과 함께 쓸 수 있는 라이선스(MIT, Apache-2.0, BSD 등)만 써요. 바꾼 뒤 `node scripts/third-party-notices.mjs`로 목록을 다시 만들어요.
- 커밋 전에 `npx tsc --noEmit -p .`가 통과해야 해요. 규칙만 담은 파일의 시험은 `node --test src/agents/boardLogic.test.ts`처럼 Node로 돌려요. 같은 규칙의 Rust 쪽은 `crates/pado-board`에서 `cargo test`로 돌려요.

## Windows가 아닌 곳에서 확인하기

Pado는 Windows가 먼저예요. 크레이트마다 `rust-toolchain.toml`이 Windows 도구 사슬을 고정해서, Linux나 macOS에서는 `cargo +stable`로 불러야 해요. `crates/` 아래 크레이트는 루트 `Cargo.toml`의 workspace 하나로 함께 빌드돼요. lock은 루트 `Cargo.lock` 하나이고, 빌드 결과는 루트 `target`에 쌓여요(git이 무시해요). `src-tauri`만 workspace 밖에서 자기 lock으로 따로 빌드돼요. 한꺼번에 시험하려면 저장소 루트에서 `cargo +stable test --workspace`를 불러요.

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
