# 공개 전 보안 점검 (2026-11)

- 대상: `main` 8f9385f 기준 `crates/pado-core`를 중심으로, 로컬 TCP 서비스·실행 경로·파일 처리·비밀값·의존성을 봤다.
- 방식: 소스 읽기가 먼저다. 확인이 필요한 곳은 임시 폴더에서 작은 재현 프로그램과 단위 테스트로 결과를 확인했다. 실제 서비스나 외부 서버에는 아무것도 보내지 않았다(의존성 점검 도구가 공개 권고 DB를 받아 오는 것은 예외).
- 심각도: 높음·중간은 고치고 회귀 테스트를 붙였다. 낮음·정보는 이 문서에만 남긴다.
- 위협 모델: Windows 데스크톱 앱이다. "다른 프로세스"에는 같은 PC의 다른 사용자와 같은 사용자의 다른 프로그램이 모두 포함된다. 사용자가 직접 연 폴더·클론한 저장소·설치하는 스킬은 내용과 이름 모두 남이 만들었을 수 있다고 본다. 에이전트는 사용자 권한의 셸을 이미 갖고 있으므로, 에이전트만 할 수 있는 일은 경계를 넘는 일로 보지 않는다.

## 요약

| # | 심각도 | 영역 | 내용 | 상태 |
|---|---|---|---|---|
| 1 | 중간 | 실행 경로 | 정션을 만들 때 `cmd /c mklink`에 경로를 따옴표 없이 넘겨, 폴더 이름의 `&`로 명령이 실행됨 | 고침 (`20c0960`, `87156fe`) |
| 2 | 중간 | 스킬 설치 | Windows에서 `skill.md`·`SKILL.md.` 같은 파일이 사용자가 검토한 `SKILL.md`를 덮어씀 (검사 우회) | 고침 (`e1740c7`) |
| 3 | 중간 | 로컬 TCP | 관문·PTY 데몬이 토큰을 확인하기 전에 첫 줄을 크기·시간 제한 없이 읽음 (아무 로컬 프로세스나 메모리·스레드를 고갈시킬 수 있음) | 고침 (`9dcce3f`) |
| 4 | 중간 | 비밀값 | 최근 작업 문맥이 셸의 따옴표 없는 비밀(`KEY=…`, `--password=…`, `Bearer …`, URL 비밀번호 등)을 가리지 않고 AI 제공자에게 보냄 | 고침 (`d03c8bb`) |
| 5 | 낮음 | 로컬 TCP | 토큰 비교가 상수 시간이 아님 | 3번과 함께 고침 |
| 6 | 낮음 | 로컬 TCP | 연결마다 스레드를 하나씩 만들고 동시 연결 수에 상한이 없음 | PTY 데몬은 해결 (`390041d`). 관문(`gate.rs`)은 R5c로 넘김 |
| 7 | 낮음 | 토큰 저장 | `pty-daemon.json`의 권한이 상속 ACL에만 기대고 명시 ACL이 없음 | 문서만 |
| 8 | 낮음 | 파일 처리 | 체크포인트 복원이 작업 폴더 안의 심볼릭 링크·정션을 따라가 씀 | 문서만 |
| 9 | 낮음 | 로그 | 관문 로그(`gate-log/*.jsonl`)에 URL이 쿼리 문자열째 남음 | 고침 (R5c, `0882106`) |
| 10 | 낮음 | 의존성 | Rust 취약점 0건. 유지보수 중단 경고와 unsound 1건(Linux 전용), npm 중간 4·낮음 3 | 문서만 |
| — | 정보 | — | 이상이 없었거나 같은 사용자 권한 안의 일인 항목 (아래 "확인했고 문제없음") | — |

## 고친 것

### 1. 폴더 이름이 명령으로 실행됨 (중간)

- 위치: `crates/pado-core/src/trial.rs`의 `link`(실제로 도달하는 곳), `crates/pado-core/src/space.rs`의 `link`(지금은 `space::link_dependencies`를 부르는 곳이 없음).
- 원인: Windows에서 정션을 `cmd /c mklink /J <to> <from>`로 만들었다. Rust의 `Command`는 공백이 없는 인자에 따옴표를 붙이지 않고, CVE-2024-24576 수정도 `.bat`/`.cmd`를 직접 실행할 때만 적용된다. 그래서 `cmd`는 경로 안의 `&`를 명령 구분자로 읽는다.
- 재현: 임시 폴더에 `r&mkdir,injected\node_modules`를 만들고 같은 방식으로 `mklink`를 부르면 정션은 만들어지고, 그와 별도로 `mkdir`도 실행돼 `injected\node_modules` 폴더가 생긴다(종료 코드 0). `,`는 cmd에서 공백처럼 구분자로 쓰이므로 공백 없이도 인자를 줄 수 있다.
- 영향: 저장소 폴더 이름에 `&…`가 들어 있으면 실행된다. 예를 들어 남이 정한 이름으로 클론했거나 압축을 풀었을 때다. 사용자가 그 폴더에서 '합쳐 보기'(`trial::run`, 테스트 명령이 확인된 상태)를 실행하면 이름 속 명령이 사용자 권한으로 실행된다. 사용자가 확인한 테스트 명령과는 관계없이 실행된다. 다만 사용자가 직접 실행해야 하고, 경로에 공백이 없어야 하며, 어차피 그 저장소의 테스트 명령을 돌리려던 참이라는 점을 고려해 중간으로 매겼다.
- 수정:
  - `space::link`를 `pub(crate)`로 바꾸고 다음처럼 고쳤다. 경로는 `raw_arg`로 큰따옴표 안에 넣는다(따옴표 안의 `&`, `|`, `^`는 cmd에서 그냥 글자다). cmd는 `/d /v:off`로 시작해 AutoRun과 지연 확장을 끈다. 따옴표 안에서도 해석되는 `%`, 그리고 `"`·`\r`·`\n`이 든 경로는 링크를 만들지 않고 오류를 낸다. 의존성 폴더가 연결되지 않을 뿐 작업은 계속된다.
  - `trial.rs`의 자체 `link`는 지우고 `crate::space::link`를 쓴다.
  - 코디네이터는 cmd 없이 windows-sys로 정션을 직접 만드는 방식을 우선 권했다. 그러려면 `Cargo.toml`의 windows-sys feature(`Win32_Storage_FileSystem`, `Win32_System_IO`, `Win32_System_Ioctl`)를 늘려야 하는데, `Cargo.toml`은 이 단위가 고칠 수 있는 파일이 아니다. 그래서 차선으로 허락받은 "따옴표 + 거부" 방식을 썼다. 후속 과제로 남긴다.
- 테스트: `space::tests::a_folder_name_is_never_read_as_a_command`, `trial::tests::a_repository_name_is_never_read_as_a_command`. 두 테스트는 `r&mkdir,injected` 폴더를 연결한 뒤 현재 폴더와 임시 폴더에 `injected`가 생기지 않았는지 본다. `%` 경로가 거부되는지, 원본 `node_modules`가 남는지도 함께 본다.

### 2. 스킬 설치 전 검사 우회 (중간)

- 위치: `crates/pado-core/src/skills.rs`의 `safe_path`·`plan`, `crates/pado-core/src/library.rs`의 `import`.
- 원인: `safe_path`는 `\`, `:`, `.`, `..`만 막았다. Windows 파일 시스템은 대소문자를 가리지 않고, 이름 끝의 `.`·공백을 버린다. 그래서 GitHub 트리에 `SKILL.md`와 함께 `skill.md`(또는 `SKILL.md.`, `SKILL.md `)가 있으면 둘이 같은 파일에 쓰인다. 사용자에게 보여 주고 `check_md`로 검사한 것은 `SKILL.md`의 내용이다. 그런데 git 트리 순서상 뒤에 오는 `skill.md`가 나중에 쓰여 그 내용으로 덮인다. `.Versions/…`나 대문자 마커 이름으로 버전 기록이나 Pado 마커 자리에 쓰는 것도 같은 원인이다.
- 영향: 설치되는 스킬은 에이전트에게 주는 지시문이다. 사용자가 무해한 `SKILL.md`를 확인하고 설치해도, 실제로는 검토하지 않은 지시문(예: 비밀 파일을 읽어 내보내라)이 설치될 수 있다. 자동 검사(`inspect`)는 모든 파일을 훑지만 정규식에 걸리지 않는 문장형 지시는 통과한다.
- 수정:
  - `safe_path`가 다음을 거부한다: 끝이 `.`·공백인 부분, `<>"|?*`·제어 문자, Windows 장치 이름(`CON`, `PRN`, `AUX`, `NUL`, `CONIN$`, `CONOUT$`, `COM1-9`, `LPT1-9`. 확장자가 붙어도 거부).
  - 새 `skills::clashing`으로 대소문자만 다른 같은 경로를 `plan`과 `library::import` 양쪽에서 거부한다.
  - `import`는 `.versions`와 마커 이름을 대소문자 무시로 비교한다.
- 테스트: `skills::tests::a_file_that_would_land_on_another_is_refused`, `library::tests::imports_a_checked_skill_and_keeps_what_was_there`(대문자 `.Versions`, 대문자 마커, `skill.md`, `SKILL.md.`를 각각 거부하고 기존 `SKILL.md`가 그대로인지 확인).

### 3. 로컬 TCP 서비스가 첫 줄을 끝없이 읽음 (중간) / 5. 토큰 비교 (낮음)

- 위치: `crates/pado-core/src/gate.rs`의 `serve`, `crates/pado-core/src/pty_daemon.rs`의 `Daemon::serve`.
- 확인한 것: 둘 다 `127.0.0.1:0`에 바인드하고 첫 줄에서 토큰을 요구한다. 관문 토큰은 환경 변수로만 전달되고, 데몬 토큰은 `%LOCALAPPDATA%\dev.pado.app\pty-daemon.json`에 있다. 토큰이 맞지 않으면 아무 응답도 하지 않는다.
- 원인: 토큰을 확인하기 전에 `read_line`/`lines()`로 줄바꿈이 올 때까지 제한 없이 읽었다. 읽기 시간 제한도 없었다. 데몬은 JSON이 아닌 줄을 `continue`로 넘겨, 토큰 없이도 연결을 계속 붙잡아 둘 수 있었다. 토큰은 `!=`로 비교했다.
- 영향: 같은 PC의 아무 프로세스(다른 사용자 포함)나 포트로 줄바꿈 없는 데이터를 계속 보내 Pado나 데몬의 메모리를 고갈시킬 수 있었다. 연결을 열어 두기만 해도 스레드가 쌓였다. 데몬이 죽으면 창보다 오래 살아남도록 둔 셸도 함께 사라진다. 토큰 비교의 시간 차이는 루프백에서도 측정하기 어려워 낮음으로 매겼다.
- 수정:
  - `gate::read_line_within`을 추가했다. 줄을 `limit` 바이트까지만 읽고, 넘치면 오류를 낸다.
  - 토큰을 받기 전에는 첫 줄을 1 MiB(`FIRST_LINE_BYTES`)·10초(`FIRST_LINE_TIME`)로 제한한다.
  - 데몬은 첫 줄이 올바른 요청이 아니거나 토큰이 틀리면 곧바로 연결을 끊는다. 토큰을 받은 뒤에는 시간 제한을 풀고, 한 메시지를 64 MiB(붙여넣기 하나)로 제한한다.
  - `gate::same_token`으로 길이가 같으면 바이트를 XOR 누적해 비교한다.
- 테스트: `gate::tests::a_stranger_cannot_make_the_gate_read_without_end`, `pty_daemon::tests::a_connection_without_the_token_gets_nothing`(추가분). 줄바꿈 없이 2 MiB를 보내면 서버가 연결을 닫는지(EOF 또는 리셋) 본다. 수정 전 코드에서는 클라이언트 읽기가 20초 시간 제한에 걸려 실패한다.

### 4. 최근 작업 문맥의 비밀 노출 (중간)

- 위치: `crates/pado-core/src/activity.rs`의 `mask_secrets`.
- 원인: `pado_board::check`의 코드용 비밀 규칙을 그대로 썼다. 이 규칙은 알려진 접두사(`ghp_`, `sk-`, `AKIA` …)와 따옴표로 감싼 `password = "…"`만 안다. 셸 명령은 대개 따옴표가 없다.
- 재현(수정 전 결과): `export OPENAI_API_KEY=abc123def456`, `mysql --password=hunter2`, `curl -H "Authorization: Bearer …"`, `git clone https://kim:s3cret@github.com/…`, `npm_…` 토큰, JWT는 모두 가려지지 않았다.
- 영향: 실패한 명령과 출력의 끝부분이 다음 메시지 앞에 붙어 외부 AI 제공자에게 전달된다. 사용자가 터미널에 입력한 자격 증명이 제공자 쪽 기록에 남을 수 있다.
- 수정: `mask_shell_secrets`를 먼저 거친다.
  - 비밀 이름(`registry::looks_secret`과 같은 기준)에 대해 `NAME=value`와 `--name=value` / `--name value`의 값만 `***`로 바꾸고 이름은 남긴다.
  - `$VAR`·`%VAR%` 참조는 그대로 둔다.
  - `Bearer` 다음 값, URL의 `user:password@`에서 비밀번호, `npm_`·`hf_`·`glpat-`·`sk_live_`·`sk_test_`·`rk_live_`·`pypi-`·`xoxe-` 토큰, JWT를 가린다.
  - 그다음에 기존 규칙을 적용한다.
- 테스트: `activity::tests::credentials_in_terminal_output_are_masked`. 위 형태들이 가려지는지 확인하고, `--author=kim`, `PATH=…`, `echo $API_KEY`, `invalid token provided`처럼 비밀이 아닌 것은 그대로 남는지도 본다.
- 남은 한계: 위치 인자로만 주는 비밀(`mysql -pSECRET`, `docker login -p x`)이나 이름 없는 임의 문자열은 여전히 못 가린다. 규칙 기반이라 완전하지 않다.

## 문서에만 남긴 것 (낮음)

6. **연결당 스레드**: 관문과 데몬은 `incoming()`마다 스레드를 만든다. 3번 수정 뒤에는 토큰 없는 연결이 10초 안에 끝나지만, 동시에 수천 개를 열면 그 시간 동안 스레드가 그만큼 생긴다. 필요하면 동시 미인증 연결 수에 상한을 둔다.
    - **PTY 데몬은 해결** (`390041d`, R5d): 토큰을 아직 주지 않은 연결이 32개면 새 연결은 스레드 없이 바로 닫는다. 그동안 창도 못 붙지만 길어야 10초다. 회귀 테스트: `pty_daemon::tests::connections_that_never_give_the_token_are_few_and_a_window_still_gets_in_after`. 관문(`gate.rs`)은 R5c로 넘겼다.
7. **토큰 파일 권한**: `pty-daemon.json`은 `std::fs::write`로 만들어 `%LOCALAPPDATA%`의 상속 ACL(본인·SYSTEM·Administrators)에 기댄다. Windows 기본 설정에서는 다른 표준 사용자가 읽을 수 없어 문제없다. 다른 OS를 지원하게 되면 0600으로 만들어야 한다(지금 데이터 폴더가 `LOCALAPPDATA` 전용이라 다른 OS 코드 경로는 없음). 같은 사용자의 다른 프로세스는 읽을 수 있지만, 그 프로세스는 이미 사용자 권한으로 셸을 띄울 수 있다.
8. **체크포인트 복원과 링크**: `checkpoint::restore`/`put_back`은 `Path::new(root).join(rel)`에 `std::fs::write`/`remove_file`을 쓴다. 작업 폴더 안의 디렉터리가 바깥을 가리키는 정션으로 바뀌어 있으면 바깥에 쓴다. 그렇게 바꿀 수 있는 것은 사용자나 그 사용자 권한의 에이전트뿐이라 경계를 넘지는 않는다. `rel`은 `clean`이 `..`·절대 경로·`.git`을 막고, `restore`의 경로는 git이 만든 것이다.
9. **관문 로그의 URL**: `gate-log/<날짜>.jsonl`의 `place`에 이동한 URL이 쿼리 문자열째 저장된다(입력한 값은 저장하지 않음). `?token=…`처럼 URL에 비밀을 담는 사이트라면 디스크에 남는다. 로그는 사용자 데이터 폴더에 있고 오래된 것부터 지워진다(`storage.rs`). 쿼리를 잘라 기록하는 것을 검토할 만하다.
   - 고침 (R5c, `0882106`): `gate::log`가 기록 직전에 `place`와 `subject`(이동은 "`<URL>` 열기"라 URL이 들어 있음) 안의 모든 주소(`://`가 있는 단어)를 `?`·`#`에서 자르고 `?…`·`#…`로 표시한다. 화면에 보이는 보고는 그대로다. 테스트: `gate::tests::the_log_keeps_no_query_of_an_address`(`?token=SECRET#also=SECRET`가 기록된 줄에 없고, `https://x.test/cb?…`로 남는지).
10. **의존성** (2026-11-20, `cargo-audit` 0.23.0, `npm audit --omit=dev`):
    - 루트 `Cargo.lock`: 취약점 0건. 유지보수 중단 14건: `async-std` (RUSTSEC-2025-0052), `instant` (2024-0384), `paste` (2024-0436), `pin-utils` (2026-0441), `proc-macro-error2` (2026-0173), `rustls-pemfile` (2025-0134), `rustybuzz` 0.14/0.20 (2026-0206), `ttf-parser` 0.20/0.21/0.25 (2026-0192), `zbus_names`·`zvariant`·`zvariant_derive` (2026-0370~0372). 대부분 GPUI·글꼴·Linux D-Bus 쪽에서 딸려 온 간접 의존성이라 바로 바꿀 수 없다.
    - `src-tauri/Cargo.lock`(기존 화면): 취약점 0건. 유지보수 중단 5건(`chrono` 2026-0543, `proc-macro-error`, `zbus_names`·`zvariant`·`zvariant_derive`). unsound 1건: `glib` 0.18.5 (RUSTSEC-2024-0429). `glib`은 Linux GTK 경로에서만 컴파일되고 Windows 빌드에는 들어가지 않는다.
    - npm(배포 의존성): 중간 4건과 낮음 3건.
      - 중간: `fflate`(손상된 ZIP64에서 `unzipSync` 무한 루프), `minimatch`(glob 패턴 DoS), 그리고 이를 끌어오는 `vscode-languageclient`·`monaco-languageclient`.
      - 낮음: `katex` 프로토타입 오염 우회와 이를 끌어오는 `@codingame/monaco-vscode-*` 2개.
      - 모두 기존(Tauri·React) 화면 쪽이고, 입력은 사용자 자신의 파일이다. `package.json`은 이 단위의 파일이 아니어서 판 올리기는 하지 않았다. 구형 화면을 걷어 낼 때 함께 정리하거나 `fflate`를 `^0.8` 최신으로 올리는 것을 권한다.

## 확인했고 문제없음 (정보)

- **바인드 주소**: 관문·PTY 데몬·`space::allocate_port`의 시험 바인드 모두 `127.0.0.1`/`Ipv4Addr::LOCALHOST`다. 팀 MCP(`team_mcp.rs`)는 stdio 서버이고, 관문에는 환경 변수의 토큰으로만 묻는다.
- **토큰 생성**: `RandomState` 두 개의 SipHash 출력을 이어 붙인다. 키는 프로세스마다 OS 난수로 정해지므로 바깥에서 예측할 수 없다. 전용 CSPRNG는 아니지만 로컬 연결 토큰으로는 충분하다.
- **재생**: 토큰은 프로세스 수명 동안 고정이다. 토큰을 아는 쪽은 같은 사용자(환경 변수·사용자 폴더 파일)뿐이라 재생을 별도로 막을 필요는 없다.
- **팀 MCP 역할**: 워커는 자기 항목에만 보고할 수 있다. 다만 셸을 가진 에이전트는 `--mcp-team`을 리더 역할로 직접 띄울 수 있다. 이는 계획서에 적힌 대로 실수를 막는 장치이지 보안 경계가 아니다.
- **에이전트·MCP 실행**:
  - `agent::on_path`는 PATH 폴더만 찾는다(현재 폴더 제외).
  - 프롬프트는 인자가 아니라 표준 입력이나 ACP로 넘어간다.
  - MCP 시장(`market.rs`)은 `cmd /c npx` 앞에서 `&|<>^%"`와 줄바꿈을 걸러 내고, 패키지 이름·버전을 정규식으로 검사한다.
  - Claude용 MCP 설정 파일에는 비밀 값 대신 환경 변수 참조만 쓴다(`registry::claude_config`).
  - 비밀은 Windows 자격 증명 관리자(`keyring`)에 둔다.
- **정션 삭제와 원본**: `space::unlink_dependencies`와 `trial::clear`는 링크를 먼저 `remove_dir`/`remove_file`로 지운다. 그 뒤에 `git worktree remove --force`와 `std::fs::remove_dir_all`(Rust 1.58.1+는 정션을 따라가지 않음)로 지운다. 작업 폴더 안 깊은 곳에 바깥을 가리키는 정션을 두고 git 2.56.0.windows.4로 `git worktree remove --force`를 실행해 봤는데, 바깥 파일은 남았다.
- **`import.rs` JSONC**: 사용자 자신의 `%APPDATA%\…\User\settings.json`만 읽고, 숫자·불 값의 편집기 키만 가져온다. 문자열 상태를 추적하고 주석을 지운 뒤 `serde_json`으로 파싱하며, `serde_json`의 재귀 한도는 128이다. 크기 제한은 없지만 남이 만든 입력이 아니다.
- **`board.json` 잠금**: `board::lock_file`이 OS 파일 잠금을 걸고, 쓰기는 임시 파일에 쓴 뒤 `rename`으로 바꾼다. `settings.json`은 네이티브 셸의 단일 프로세스 쓰기만 확인했다.
- **파일 바뀜 알림**(`filenotify.rs`): 경로와 줄 범위만 담고 파일 내용은 담지 않는다.

## 이번에 보지 못한 것

- `crates/pado-native/src/skillfetch.rs`와 그 밖의 네트워크 호출부: R4가 고치는 중이라 손대지 않았다.
- 기존 Tauri·React 화면의 웹뷰 권한(`src-tauri/capabilities`)과 프런트엔드 XSS.
- `pado-native` UI 코드 전반, LSP 서버 설치(`servers.rs`의 npm 실행), 데스크톱 도구 내려받기(`desktop.rs`의 SHA-256 검사)는 훑어보기만 했다.
- 자격 증명 관리자 항목 이름과 삭제 흐름은 코드만 읽었다(실행 확인 없음).

## 2차 점검 (2026-11-20)

- 대상: `WRL-SPR/p6-completion-list` 383d0dc(R1·R3·R4·R5·R7·P1~P6 포함)에서 갈라진 `WRL-SPR/r5b-security`. R6a의 충돌 보고(`crates/pado-native/src/crash.rs`)는 아직 이 브랜치에 없어 `WRL-SPR/r6-crash-measure`에서 읽기만 했다.
- 범위: 1차 이후 새로 생긴 바깥 데이터·권한 경로. P1 로그인 빌려주기, P2 언어 서버 설치, P4 VSIX 가져오기, R3 업데이트, R4 오프라인 관문, P3 원본 기록, P6 자동완성, R6a 충돌 보고.
- 방식과 위협 모델은 1차와 같다. 다른 Windows 계정으로 띄우는 재현은 하지 않았다. 13번은 소스와 Chromium·Windows의 알려진 동작에 근거한다.

### 요약

| # | 심각도 | 영역 | 내용 | 상태 |
|---|---|---|---|---|
| 11 | 중간 | P1 로그인 빌려주기 | `github.io`·`co.nz`처럼 남들이 그 아래에 이름을 등록하는 이름을 한 사이트로 봄. 그래서 `me.github.io`나 `shop.co.nz`를 빌려주면 그 아래 모든 사이트의 쿠키가 작업 브라우저로 복사됨 | 고침 (`9bee589`) |
| 12 | 중간 | P3 원본 기록·R6a 충돌 보고 | 비밀 가림이 JSON의 `"DB_PASSWORD":"…"`, `"Authorization":"…"` 형태를 가리지 못함. 원본 기록은 JSON 줄 그대로이고, 복사해 버그 보고에 붙여도 된다고 약속함 | 고침 (`5bfe1ec`) |
| 13 | 중간 | P1 로그인 빌려주기 | 빌려준 쿠키가 든 작업 브라우저의 DevTools 포트(`127.0.0.1`, 인증 없음)에 같은 PC의 다른 Windows 사용자도 접속해 쿠키를 읽을 수 있음 | 고침 (R5c, `8483724`) |
| 14 | 낮음 | P1 | 파이프를 상속 가능한 핸들로 만듦. 그 사이 다른 스레드가 띄운 프로세스가 파이프 끝을 물려받을 수 있음 | 고침 (R5c, `8483724`, 아래 14번) |
| 15 | 낮음 | P2 | 교체 설치 중 마지막 `rename`이 실패하면 기존 서버는 `.old`로 밀려나고 새 것도 없음 | 해결 (`045baa2`) |
| 16 | 낮음 | P2·R3 | `tar`·`msiexec`를 이름으로 찾음(Rust는 실행 파일 폴더를 System32보다 먼저 봄) | 해결 (`045baa2`, `4c4fa36`) |
| 17 | 낮음 | P4 | 테마·스니펫 항목 수에 상한이 없어 같은 8 MiB JSON을 수만 번 읽게 할 수 있음. 끝이 `.`인 확장 id가 다른 확장 폴더와 겹침 | 해결 (`36ca5c7`) |
| 18 | 낮음 | R3 `release.yml` | minisign 비밀 키(암호로 잠긴 것)와 SignPath 토큰이 잡(job) 단위 환경 변수라 `cargo test`·빌드 스크립트·외부 액션 모두에 보임 | 해결 (`3136034`) |
| 19 | 낮음 | R4 | `url::host_of`가 `\`를 경로 구분자로 보지 않음. 그래서 `http://evil.com\@127.0.0.1/`을 로컬로 판정하지만 reqwest는 `evil.com`으로 감. 지금 도달하는 호출부는 없음 | 해결 (`bd4fff7`) |
| 20 | 낮음 | P3 | 원본 기록이 줄을 4,000자로 자른 뒤 가림. 경계에 걸린 토큰의 앞부분이 남을 수 있음 | 해결 (`fbe9567`) |
| 21 | 낮음 | 의존성 | Rust 취약점 0건(유지보수 중단 14건은 1차와 같음), npm 배포 의존성 0건 | 문서만 |
| — | 정보 | — | 확인했고 문제없는 항목 (아래) | — |

### 11. 빌려주는 범위가 한 사이트를 넘음 (중간)

- 위치: `crates/pado-core/src/browserlogin.rs`의 `site_of`·`site_for`.
- 원인: 사이트를 "마지막 두 라벨, 짧은 국가 목록(`co.kr`, `co.uk` …) 아래면 세 라벨"로 정했다. 목록에 없는 국가 2단계(`co.nz`, `com.sg`, `co.in` 등)와 사용자마다 하위 이름을 주는 호스팅(`github.io`, `vercel.app`, `pages.dev` …)은 이름 전체가 한 사이트로 잡혔다. 쿠키는 `on_site(domain, site)`로 고르므로 그 아래 모든 도메인의 쿠키가 복사됐다.
- 영향:
  - 사용자가 `me.github.io`에 빌려주면 개인 브라우저가 가진 `*.github.io` 쿠키 전부가 작업 브라우저로 들어간다. `shop.co.nz`에 빌려주면 다른 뉴질랜드 사이트(은행 등)의 로그인까지 들어간다. 작업 브라우저는 에이전트가 조종하고 읽을 수 있다.
  - 열쇠 메뉴는 작업 브라우저가 보고 있는 페이지의 사이트를 먼저 제안한다(`workspace/browser_login.rs`의 `page_site`). 그 페이지는 에이전트가 고를 수 있다. 화면에 `github.io`처럼 그럴듯한 이름이 뜨므로 사용자가 알아채기 어렵다.
  - 사용자가 직접 빌려주기를 눌러야 하므로 중간으로 매겼다.
- 수정:
  - 두 글자 국가 이름 아래의 2단계는 세 라벨을 사이트로 본다. `co`, `com`, `or`, `ac`, `go`, `gov`, `edu`, `ne` 등이고, 한국의 `es`·`ms`·`hs`·`sc`·`kg`도 넣었다.
  - `SHARED_HOSTS` 목록(`github.io`, `vercel.app`, `netlify.app`, `pages.dev`, `web.app`, `herokuapp.com`, `azurewebsites.net`, `blogspot.com` 등)도 세 라벨을 사이트로 본다.
  - 그런 이름 자체(`github.io`, `co.nz`)는 `site_for`가 거부한다.
  - 완전한 공개 접미사 목록(PSL)은 아니다. `Cargo.toml`을 바꿀 수 없어 PSL 크레이트 대신 규칙과 목록을 썼다. 목록에 없는 호스팅은 여전히 넓게 잡힌다. 후속으로 `publicsuffix`나 `psl` 크레이트를 검토할 만하다.
- 테스트: `browserlogin::tests::a_shared_name_is_never_lent_whole`.
  - 개인 브라우저가 `me.github.io`와 `you.github.io`, `.bank.co.nz`와 `.shop.co.nz` 쿠키를 가진 상태에서 빌려주면 한 사이트씩만 복사되는지 본다.
  - `github.io`·`co.nz`·`vercel.app`가 거부되는지, `t.co`·`go.dev`는 그대로인지도 본다.
  - 수정 전 코드에서는 `site_of("me.github.io")`가 `github.io`라 실패한다.

### 12. JSON 안의 비밀이 가려지지 않음 (중간)

- 위치: `crates/pado-core/src/activity.rs`의 `mask_secrets`(새 `mask_json_secrets`). 쓰는 곳: P3 원본 기록(`native_ui/agent_log.rs`), 최근 작업 문맥, R6a 충돌 보고(`crash.rs`의 `clean`).
- 원인:
  - 1차에서 셸 형태(`NAME=value`, `--name value`, `Bearer …`)를 더했지만 JSON의 `"이름": "값"`은 몰랐다.
  - 코드 검사 규칙(`assigned_secret`)은 `api_key` 앞이 `_`이면(`OPENAI_API_KEY`) 넘어가고, 값이 12자 미만이어도 넘어간다. JSON 문자열 안의 `\"…\"` 형태도 읽지 못한다.
- 재현(수정 전 결과): `{"env":{"DB_PASSWORD":"hunter2"}}`, `{"headers":{"Authorization":"Basic dXNlcjpwYXNz"}}`, 도구 결과 안의 `{\"api_key\": \"abc123\"}`가 모두 그대로 남았다.
- 영향:
  - 원본 기록은 에이전트가 보낸 JSON 줄을 그대로 보여 주고 "복사" 단추가 있다. 화면 설명은 가림 처리가 돼 있으니 버그 보고에 붙여도 된다고 말한다.
  - 에이전트가 `.env`나 설정 파일을 읽은 결과, MCP 설정, HTTP 헤더가 그대로 클립보드로 가서 공개 이슈에 붙을 수 있다.
  - 충돌 보고의 메시지(`unwrap()`이 찍은 값 등)도 같다.
- 수정: `mask_json_secrets`가 먼저 돈다.
  - 키가 비밀 이름(`registry::looks_secret`과 같은 기준)이거나 `Authorization`·`Proxy-Authorization`·`Cookie`·`Set-Cookie`이고 값이 문자열이면 값을 `***`로 바꾼다.
  - `\"이름\":\"값\"`(JSON 문자열 안의 JSON)도 같은 방식으로 처리한다. 줄 끝에서 잘린 값은 끝까지 가린다.
  - `$VAR`·`%VAR%` 참조, 빈 값, 숫자는 그대로 둔다.
- 테스트: `activity::tests::credentials_in_terminal_output_are_masked`에 위 형태들을 더했다. `input_tokens`, `author`, `"token":"$GITHUB_TOKEN"`, `keyboard`처럼 비밀이 아닌 것은 그대로 남는지도 본다.
- 남은 한계: 이름이 비밀처럼 보이지 않는 키(`"value":"…"`, `"p":"…"`) 아래의 비밀은 여전히 못 가린다. 규칙 기반이다.

### 13. 빌려준 로그인이 든 작업 브라우저의 포트 (중간, 고침 → R5c `8483724`)

- 위치: `crates/pado-core/src/taskbrowser.rs`의 `args`(`--remote-debugging-port`), `browserlogin.rs`의 `lend`·`Socket::connect`.
- 내용:
  - 작업 브라우저는 에이전트의 브라우저 도구가 붙도록 `127.0.0.1:<포트>`에 DevTools를 연다. 이 포트에는 인증이 없고, Windows의 루프백 TCP는 사용자를 가리지 않는다.
  - 그래서 같은 PC에 로그인해 있는 다른 Windows 사용자나 다른 계정으로 도는 서비스가 `netstat`으로 포트를 찾아 `Storage.getCookies`를 부를 수 있다. 빠른 사용자 전환으로 뒤에 떠 있는 세션도 포함된다.
  - P1 전에는 이 브라우저에 작업용 세션만 있었다. 지금은 사용자의 실제 로그인 쿠키가 들어간다.
  - 또 `lend`는 그 포트에서 응답하는 것을 작업 브라우저로 믿는다. 작업 브라우저 창이 닫힌 뒤 다른 사용자가 같은 포트를 먼저 잡으면, 개인 브라우저의 쿠키를 그 프로그램에 보낸다.
- 개인 브라우저는 파이프로만 읽으므로 이 문제가 없다. 같은 사용자의 프로그램이 읽을 수 있는 것은 P1 문서가 이미 밝힌 한계다.
- R5b에서 고치지 않은 이유:
  - 작업 브라우저를 `--remote-debugging-pipe`로 띄우고, Pado가 추측할 수 없는 경로(`ws://127.0.0.1:<p>/<무작위 토큰>`)의 WebSocket으로 중계해야 한다.
  - 이는 `taskbrowser.rs`, `gate.rs`(Playwright MCP의 `--cdp-endpoint`), `agentcursor.rs`를 함께 바꾸는 기능 규모의 변경이고 이 단위의 파일 범위를 넘는다.
  - 포트 주인 확인(`GetExtendedTcpTable`로 PID를 얻고 그 프로세스의 사용자 SID 비교)은 바꿔치기만 막는다. 정상 포트를 읽는 것은 못 막는다.
- 결정(2026-11-20, 코디네이터): 1.0 전에 반드시 고칠 후속 단위 R5c로 넘긴다.
- R5c를 위한 정리 (이 브랜치 `734277f` 기준 줄 번호):
  - 포트를 여는 곳: `crates/pado-core/src/taskbrowser.rs:45`(`args`의 `--remote-debugging-port`, 창 있는 작업 브라우저)와 `:347`(`light_args`, 가벼운 브라우저). 포트는 `:91`(가벼운 브라우저는 `:365`)에서 `TcpListener::bind("127.0.0.1:0")`로 고른 뒤 놓는다.
  - 포트로 상태를 판단하는 곳: `taskbrowser.rs:66` `answers`, `:72` `ensure`, `:295` `devtools_get`, `:382` `edge_on`(netstat로 포트의 PID), `:395` `end`, `:421` `port`, `:328` `Light`.
  - 포트에 붙는 곳:
    - `crates/pado-native/src/workspace/tasks.rs:488-489`: `gate::playwright`에 `--cdp-endpoint http://127.0.0.1:<포트>`를 넘긴다(에이전트의 Playwright MCP).
    - `crates/pado-native/src/workspace/agents.rs:264-268`과 `crates/pado-core/src/flows.rs:293`: 흐름 실행기에 `http://127.0.0.1:<포트>`를 넘기고, `runner.mjs:330`이 `chromium.connectOverCDP(cdp)`로 붙는다.
    - `crates/pado-core/src/agentcursor.rs:82` `watch`(`taskbrowser.rs:107`에서 시작), `:105-110`: `/json/version` → `webSocketDebuggerUrl` → `tungstenite::connect`.
    - `crates/pado-core/src/browserlogin.rs:243-247` `Socket::connect`, `:724` `task_browser`, `:759` `lend`, `:806` `sweep`.
    - `crates/pado-native/src/workspace/browser_login.rs:31-32` `page_site`(`/json/list`).
  - Playwright MCP(`@playwright/mcp@0.0.83`, `gate.rs:435`)의 `--cdp-endpoint` 확인 결과: 로컬 npx 캐시의 `playwright-core/lib/coreBundle.js`에서 `connectOverCDP(config.browser.cdpEndpoint, { headers: config.browser.cdpHeaders, … })` → `urlToWSEndpoint`가 `ws`로 시작하는 주소를 **그대로**(경로 포함) 쓴다. http 주소일 때만 `/json/version/`을 묻는다. 따라서 `ws://127.0.0.1:<p>/devtools/browser/<무작위 토큰>`을 받아들인다. `--cdp-header "Authorization: …"`도 지원하므로 헤더 방식도 가능하다. `runner.mjs`도 같은 `connectOverCDP`라 ws 주소를 그대로 받는다.
  - 권장 설계:
    - 작업 브라우저(창 있는 것과 가벼운 것 모두)를 `--remote-debugging-pipe`로 띄운다. `browserlogin.rs`의 `pipe::spawn`(14번의 상속 경쟁도 함께 고칠 것)을 `taskbrowser`로 옮겨 같이 쓴다.
    - Pado가 `127.0.0.1:0`에 WebSocket 중계를 열고, 작업마다 32바이트 무작위 토큰을 만든다. `GET /devtools/browser/<토큰>` 업그레이드만 받고, 다른 경로나 `/json/*`는 바로 끊는다. 토큰 비교는 `gate::same_token`을 쓰고, 첫 요청 읽기는 1차 3번처럼 크기·시간을 제한한다.
    - 중계는 WebSocket 텍스트 프레임과 파이프의 NUL 구분 메시지를 그대로 옮긴다. 여러 클라이언트(에이전트 MCP, 흐름 실행기, 에이전트 커서, Pado 자신)가 동시에 붙으므로, 클라이언트마다 `id`를 다시 매겨 응답을 돌려주고 이벤트(`sessionId` 포함)는 그 세션을 연 클라이언트에게 보낸다. 브라우저 수준 이벤트는 모두에게 보낸다.
    - Pado 내부(`agentcursor`, `browserlogin`, `page_site`)는 중계를 거치지 않고 파이프에 직접 붙어도 된다. `/json/list` 대신 `Target.getTargets`를 쓴다.
    - "살아 있는지"는 포트 응답 대신 자식 프로세스 핸들로 판단한다. 닫기는 `taskkill`/`edge_on` 대신 그 핸들로 한다. 이러면 `netstat` 파싱과 포트 바꿔치기 문제도 사라진다.
    - 토큰은 MCP 인자(`--cdp-endpoint ws://…/<토큰>`)로만 넘긴다. 다른 사용자는 남의 프로세스 명령줄을 읽을 수 없다. 같은 사용자는 원래 경계 밖이다.
    - 회귀 테스트: 토큰 없이 또는 틀린 토큰으로 붙으면 업그레이드가 거부되는지, `/json/version`이 아무것도 주지 않는지, 맞는 토큰으로 `Storage.getCookies`가 되는지, 두 클라이언트의 `id`가 섞이지 않는지 본다.
- 수정 (R5c, `8483724`, 위 설계대로):
  - 작업 브라우저와 가벼운 브라우저 모두 `--remote-debugging-pipe`(+ `--edge-skip-compat-layer-relaunch`)로 띄운다. `--remote-debugging-port`·`--remote-allow-origins`는 없다. 파이프 실행(`pipe::spawn`)은 `browserlogin.rs`에서 `taskbrowser.rs`로 옮겨 개인 브라우저 읽기와 같이 쓴다.
  - `taskbrowser::relay`가 `127.0.0.1:0`에서 `ws://127.0.0.1:<p>/devtools/browser/<64자 16진수 토큰>`만 받는다. 요청 머리는 `read_line_within`으로 1 MiB·10초(`FIRST_LINE_BYTES`·`FIRST_LINE_TIME`) 안에서 읽고, 토큰은 `gate::same_token`으로 비교한다. 경로·토큰이 틀리거나, `Upgrade: websocket`·`Sec-WebSocket-Key`가 없거나, `Origin` 머리가 있으면(웹 페이지의 요청) 아무 답 없이 끊는다. `/json/*`는 없다.
  - 클라이언트마다 `Target.attachToBrowserTarget`으로 브라우저 세션을 따로 연다. 세션 없는 호출은 그 세션으로 보내고, `id`는 파이프에서 다시 매겨 답에서 되돌린다. 이벤트는 세션 주인에게만 가고, 그 세션에서 열린 세션(`Target.attachedToTarget`, 답의 `sessionId`)도 같은 주인 것이 된다. 남의 세션을 지목한 호출은 `-32001`로 거절한다. 클라이언트가 나가면 그 세션을 `Target.detachFromTarget`으로 닫는다.
  - 주소(토큰 포함)를 넘기는 곳: Playwright MCP에는 명령줄 대신 비밀값(`McpServer::given`)으로 `PLAYWRIGHT_MCP_CDP_ENDPOINT`(`gate::PLAYWRIGHT_CDP_ENDPOINT`)를 준다. 이 값은 Claude Code 설정에 `${PADO_MCP_…}`로, Codex에는 `env_vars`로, ACP에는 stdin으로만 간다. 흐름 실행기에는 환경 변수 `PADO_CDP_ENDPOINT`로 준다. 에이전트 커서(`agentcursor::watch`), 로그인 빌려주기(`browserlogin::Socket::connect`), 열쇠 메뉴의 현재 사이트(`page_site`, `/json/list` 대신 `Target.getTargets`)도 같은 중계로 붙는다.
  - 살아 있는지는 중계(파이프)와 프로세스 핸들로 판단하고, 닫기는 `Browser.close` 뒤 그 핸들로 기다리고 남으면 `taskkill /T`로 끝낸다. 핸들을 쥐고 있어 PID가 재사용되지 않는다. `netstat` 파싱(`edge_on`)과 `devtools_get`은 없어졌다. 사용자가 창을 닫으면 Edge가 끝나고, 다음 사용 때 새로 띄운다.
- 테스트:
  - `taskbrowser::tests::only_the_token_reaches_a_task_browser`: `/json/version`·`/json/list`, 토큰 없음·빈 토큰·한 글자 틀린 토큰·절반 토큰·`/devtools/page/<토큰>`, `Origin` 있는 요청, 줄바꿈 없는 2 MiB가 모두 아무 바이트도 받지 못하고 닫히는지. 맞는 토큰으로 `Storage.getCookies`가 되는지. 중계를 멈추면 연결이 끊기는지.
  - `taskbrowser::tests::clients_of_one_browser_dont_mix`: 두 클라이언트가 같은 `id` 1을 써도 각자 답을 받고, 파이프에서는 다른 `id`·다른 세션인지. A가 붙인 페이지 이벤트는 A만 받고, B가 A의 페이지나 브라우저 세션을 쓰면 `-32001`인지. JSON이 아닌 것을 보낸 클라이언트만 끊기는지.
  - `taskbrowser::tests::the_relay_upgrades_only_its_own_request`, `messages_on_a_pipe_are_split_at_their_nul`, `a_task_browser_has_no_port_and_its_own_profile`(인자에 포트·허용 출처가 없음).
  - 실제 Edge(`--ignored`, 2026-11-20 통과): `taskbrowser::tests::real_task_browser_has_no_port`(창 있는 작업 브라우저와 가벼운 브라우저를 띄운 뒤 그 프로필을 쓰는 모든 `msedge.exe` PID가 `netstat -ano`에서 LISTENING 0개, 토큰 없는 주소 거부, 토큰으로 `Target.getTargets`·`Storage.getCookies`, 창을 닫으면 닫힌 것으로 보고 새로 띄움, 닫은 뒤 Edge 프로세스 0개), `real_playwright_attaches_through_the_relay`(고정한 Playwright MCP 0.0.83이 환경 변수의 주소로 붙어 `browser_navigate`, 에이전트 커서가 같은 브라우저에 붙은 채), `flows::tests::real_flow_runs_through_a_task_browsers_relay`(흐름 실행기 `connectOverCDP`), `agentcursor::tests::agent_cursor_is_drawn_in_a_task_browser`, `browserlogin::tests::real_edge_loan_end_to_end`·`real_edge_profile_is_read_through_a_pipe`, `taskbrowser::tests::a_task_browser_never_signs_in_to_the_users_account`.
- 남은 한계: 다른 Windows 계정으로 실제 접속해 보는 재현은 하지 않았다(포트가 없으므로 netstat로 대신 확인). 같은 사용자의 프로그램은 Pado나 Playwright MCP 프로세스의 환경 변수를 읽어 토큰을 얻을 수 있다. 이는 원래 경계 밖이다.

### 문서에만 남긴 것 (낮음)

15~20번은 R5d에서 고쳤다. 각 항목 끝의 "해결"에 커밋과 회귀 테스트를 적었다.

14. **파이프 핸들 상속 경쟁** (`browserlogin.rs`의 `pipe::spawn`):
    - `CreatePipe`가 상속 가능한 핸들을 만들고, `CreateProcessW`로 Edge를 띄운 뒤에 닫는다. Edge에는 `PROC_THREAD_ATTRIBUTE_HANDLE_LIST`로 두 핸들만 넘긴다.
    - 그러나 그사이 Pado의 다른 스레드가 `std::process::Command`(상속 허용, 목록 없음)로 띄운 프로세스(git, 셸, 언어 서버)는 이 두 끝을 모두 물려받는다.
    - 그 프로세스가 오래 살면 Edge가 끝나도 Pado의 읽기가 EOF를 받지 못한다. 감시 스레드는 Edge만 끝내므로 빌려주기 스레드가 멈추고, 열쇠 메뉴가 "진행 중"에 머문다.
    - 물려받은 프로세스가 가짜 응답을 쓸 수도 있지만, 그것은 Pado의 자식이고 같은 사용자다.
    - 고치려면 핸들을 상속 불가로 만들고, Pado의 다른 프로세스 생성과 같은 잠금 아래에서만 상속으로 바꾸거나 `DuplicateHandle`로 넘겨야 한다.
    - 고침 (R5c, `8483724`, `taskbrowser::pipe::spawn`):
      - 파이프를 상속 불가로 만들고, 자식 쪽 두 끝만 `CreateProcessW` 바로 앞에서 상속 가능으로 바꿨다가 바로 뒤에 닫는다. Pado 자신의 파이프 실행끼리는 잠금으로 한 번에 하나다.
      - 표준 라이브러리 `Command`는 Pado가 잡을 수 없는 자기 잠금을 쓰므로 그 짧은 구간의 경쟁은 남는다. 그래서 끝남을 파이프 EOF가 아니라 프로세스 핸들로 판단한다. Edge가 끝나면 감시 스레드가 읽기 스레드의 막힌 `ReadFile`을 `CancelSynchronousIo`로 취소한다. 개인 브라우저 읽기(`Piped`)도 채널로 받으므로, 다른 프로세스가 끝을 쥐고 있어도 빌려주기가 멈추지 않는다.
15. **P2 교체 설치의 중간 실패**:
    - `install`은 기존 폴더를 `<id>.old`로 옮긴 뒤 새 폴더를 제자리로 옮긴다. 두 번째 `rename`이 실패하면(백신이 잡고 있는 등) 서버가 없는 상태가 되고 `.old`가 남는다. 다음 설치가 `.old`를 지우므로 쌓이지는 않는다.
    - 안전 문제는 아니다. 실패하면 `.old`를 되돌리기를 권한다.
    - 해시는 압축을 풀기 전에 검사한다. 내용이 고정돼 있으므로 zip slip·정션 문제는 고정된 공식 파일에만 해당한다. Windows `tar`는 `..`와 절대 경로를 거부한다.
    - **해결** (`045baa2`, R5d): 교체를 `swap`으로 떼어, 새 폴더를 옮기지 못하면 `.old`를 제자리로 되돌린다. 회귀 테스트: `lspinstall::tests::a_swap_that_fails_halfway_puts_the_old_server_back`.
16. **이름으로 찾는 실행 파일**:
    - `lspinstall::unpack`의 `tar`, `updater::install_command`의 `msiexec`는 이름만 준다. Rust는 Windows에서 실행 파일 폴더, System32, Windows 폴더, PATH 순으로 찾고 현재 폴더는 찾지 않는다.
    - Pado는 사용자별 설치(`%LOCALAPPDATA%\Programs`)라 그 폴더에 `msiexec.exe`를 둘 수 있는 것은 같은 사용자뿐이다. `%SystemRoot%\System32\…` 전체 경로를 쓰면 더 단단하다.
    - `lspinstall::on_path`는 PATH의 상대 경로 항목도 따른다(같은 사용자의 설정).
    - **해결** (`045baa2`, `4c4fa36`, R5d): 새 `lspinstall::system_program`이 `GetSystemDirectoryW`로 Windows가 알려 주는 System32 경로에서 `tar.exe`·`msiexec.exe`를 쓴다(환경 변수 `SystemRoot`에 기대지 않음). 거기 없을 때만 이름으로 찾는다. 회귀 테스트: `lspinstall::tests::windows_programs_are_taken_from_system32_whatever_the_environment_says`, `updater::tests::the_installer_runs_from_the_temporary_folder_and_never_names_the_data_folder`.
17. **P4 자원과 이름**:
    - `unzip`은 파일 하나 8 MiB, 합계 32 MiB, 압축 해제 상한(`decompress_to_vec_with_limit`)을 지키므로 압축 폭탄은 막힌다.
    - 그러나 `contributes.themes`·`snippets`의 항목 수에는 상한이 없다. 8 MiB짜리 `package.json`에 같은 8 MiB 파일을 가리키는 항목 수만 개를 두면, 가져오기 스레드가 그만큼 읽고 파싱한다(CPU 사용, 앱이 멈춘 듯 보임). 항목 수를 200개 정도로 자르기를 권한다.
    - 확장 id `a.b.`는 Windows가 끝의 `.`를 버려 `a.b` 폴더와 겹친다(다른 확장에서 가져온 것을 덮음). `extension_id`에서 끝 `.`를 거부하면 된다.
    - 로컬 확장 폴더에서는 마지막 파일의 심볼릭 링크만 거부하고 중간 폴더의 정션은 따라간다. 그 폴더는 같은 사용자의 다른 편집기 것이라 경계를 넘지 않는다.
    - **해결** (`36ca5c7`, R5d): 테마·스니펫은 각각 200개까지만 가져오고 나머지는 "`themes: +N`"으로 목록에 남긴다. 가져오기 한 번에 읽는 바이트를 64 MiB로 묶어(`Budget`), 넘으면 그 항목을 읽을 수 없음으로 둔다. VSIX에서 꺼내 두는 JSON 파일은 4,096개까지다(합계 32 MiB 상한은 원래 있음). 확장 id는 끝이 `.`이면 거부한다. 회귀 테스트: `vsix::tests::one_file_named_thousands_of_times_is_read_only_so_far`, `a_vsix_of_many_small_files_is_refused`, `an_id_that_windows_would_shorten_is_refused`.
18. **`release.yml`의 비밀 범위와 R3**:
    - `PADO_UPDATE_MINISIGN_KEY`와 `SIGNPATH_API_TOKEN`이 잡의 `env`에 있다. 그래서 `cargo test`·`cargo build`(모든 의존성의 build.rs·proc-macro), `Swatinem/rust-cache`, `upload-artifact`, `action-gh-release`가 모두 읽을 수 있다.
    - minisign 키는 암호로 잠겨 있고, 암호(`PADO_UPDATE_MINISIGN_PASS`)는 그 단계에만 있다. 바로 서명할 수는 없지만, 키 파일이 밖으로 나가면 암호를 오프라인에서 대입해 볼 수 있다.
    - 각 비밀을 쓰는 단계의 `env`로 옮기고, 조건은 잡 수준의 불 값(`HAS_SIGNPATH: ${{ secrets.SIGNPATH_API_TOKEN != '' }}` 같은 것)으로 바꾸기를 권한다. 출시 흐름을 실제로 돌려 확인해야 하는 변경이라 이번에는 하지 않았다.
    - 그 밖의 R3는 확인했고 문제없다: 서명 확인 → 파싱 → 주소·크기 확인 순서, 다운그레이드 거부(`newer_than`), 이 저장소 릴리스 주소 고정, 받은 뒤와 `msiexec` 직전의 두 번 해시 확인, 고정된 `msiexec` 인자.
    - 임시 폴더 `%TEMP%\pado-update`는 사용자별이라 다른 사용자가 바꿔치기할 수 없다. 같은 사용자는 해시 확인과 `msiexec`가 파일을 여는 사이에 바꿀 수 있지만, 경계를 넘지 않는다.
    - 오래된 매니페스트만 계속 보여 주는 동결 공격은 업데이트 알림을 막을 뿐 설치시키지는 못한다.
    - **해결** (`3136034`, R5d): 잡의 `env`에는 설정 여부(`HAS_SIGNPATH`, `HAS_MINISIGN_KEY`, 불 값)만 둔다. `PADO_UPDATE_MINISIGN_KEY`는 `Update manifest` 단계의 `env`로 옮겼다. SignPath 토큰은 원래 서명 단계의 `with:`로만 넘기고 있었다. `actionlint` 통과. 출시 흐름 자체는 실제 태그로 돌려 보지 않았다.
19. **R4 `host_of`와 역슬래시**:
    - WHATWG URL(reqwest)은 `http(s)` 주소의 `\`를 `/`로 읽지만 `host_of`는 그렇지 않다. 그래서 `http://evil.com\@127.0.0.1/`을 `allow`는 `127.0.0.1`(로컬, 허용)로 보고 reqwest는 `evil.com`에 연결한다.
    - 지금 `net::allow`를 부르는 곳은 모두 고정 주소(`detect`, `lsp_servers`, 데스크톱 도구, `flows`)이거나 `reqwest::Url`로 정규화한 문자열(`provider`, `skillfetch`, `vsixfetch`, 리다이렉트 정책)이다. 업데이트의 `get`은 오프라인이면 먼저 거부한다. 그래서 도달하는 우회는 없다.
    - 다만 앞으로 원문 문자열을 넘기는 호출부가 생기면 우회가 된다. `host_of`가 `\`도 구분자로 보거나 `allow`가 `url` 크레이트로 파싱하기를 권한다.
    - 10진수 IP(`http://2130706433/`), 퍼센트 인코딩, 전각 문자, IPv4 매핑 IPv6(`::ffff:127.0.0.1`)는 `host_of`가 로컬로 보지 않으므로 거부 쪽으로 실패한다. `localhost.`는 로컬로 본다(Windows에서 루프백으로 풀림).
    - 허용 목록의 이름은 DNS로 푼다. 사용자가 회사 이름을 적는 것이므로, DNS 리바인딩은 그 회사 DNS를 믿는 선택의 문제다. 로컬 판정 자체는 DNS를 쓰지 않는다.
    - **해결** (`bd4fff7`, R5d): `host_of`(`crates/pado-core/src/url.rs`)가 `\`도 `/`처럼 호스트의 끝으로 본다. 그래서 위 주소는 `evil.com`이 되어 오프라인에서 거부된다. `http:\\evil.com…`·`http:/\evil.com…`처럼 `://`가 없는 변형은 호스트가 비어 거부된다. 회귀 테스트: `url::tests::a_backslash_ends_the_host_as_reqwest_reads_it`, `net::tests::a_backslash_does_not_pass_another_host_off_as_this_computer`.
20. **원본 기록의 자르기 순서**: `RawLog::push`는 4,000자로 자른 뒤 가린다. 경계에서 잘린 `ghp_…` 토큰이 최소 길이에 못 미치면 앞부분이 남는다. 가린 뒤에 자르기를 권한다.
    - **해결** (`fbe9567`, R5d): 줄 전체를 가린 뒤 4,000자로 자른다. 회귀 테스트: `native_ui::agent_log::tests::what_looks_like_a_credential_is_masked_and_only_the_last_lines_are_kept`(경계에 걸린 `ghp_…`의 앞 12자가 남지 않는지).
21. **의존성** (2026-11-20, `cargo-audit` 0.23.0, `npm audit --omit=dev`):
    - 루트 `Cargo.lock`(771개): 취약점 0건. 유지보수 중단 경고 14건은 1차와 같다.
    - R7로 기존 화면이 빠져 `src-tauri/Cargo.lock`이 없다. npm 배포 의존성 취약점도 0건이다(1차의 `fflate`·`minimatch`·`katex` 건이 사라짐).

### 확인했고 문제없음 (정보)

- **P1 개인 브라우저**: 포트가 없다. 파이프는 `PROC_THREAD_ATTRIBUTE_HANDLE_LIST`로 두 핸들만 Edge에 넘긴다(14번의 경쟁은 Pado의 다른 자식 쪽 문제). `--headless=new --disable-extensions`로 띄우고 30초 감시 뒤 끝낸다. 응답은 64 MiB까지만 받는다.
- **P1 쿠키 값**:
  - `Cookie`의 `Debug`는 값을 찍지 않는다. 오류 문구는 DevTools의 `message`만 쓴다.
  - `lent.json`에는 사이트 이름만 쓰고, `eprintln!`은 작업·사이트 이름만 찍는다.
  - 원본 기록·충돌 보고에 쿠키가 들어갈 길은 없다. 쿠키는 Pado 메모리와 두 브라우저 사이만 오간다.
- **P1 회수**:
  - 실패하면 메모리와 `lent.json`에 남는다. 종료할 때 `take_back_all`, 다음 시작에 `sweep`이 다시 회수한다. 창이 열린 작업은 다음으로 미룬다.
  - 회수는 작업 브라우저에서 그 사이트의 쿠키를 모두 지우고, 남았는지 다시 읽어 확인한다.
  - `__Host-` 쿠키는 호스트 전용 도메인(`github.com`)이라 `on_site`에 잡힌다. `SameSite`·`Secure`·`sourceScheme`·`sourcePort`는 그대로 옮긴다.
- **P1 동시 빌려주기**: 개인 프로필은 `lockfile`과 Edge의 단일 인스턴스 규칙 때문에 한 번에 하나만 열리고, 두 번째는 오류로 끝난다. 화면은 `busy`로 한 번에 하나만 보낸다.
- **P2 고정**:
  - 버전과 내용(npm `sha512` SRI, GitHub SHA-256)이 코드에 박혀 있고, 압축을 풀기 전에 전체 바이트로 확인한다.
  - 받는 쪽(`workspace/lsp_servers.rs`의 `fetch`)은 https와 네 호스트만 허용하고, 리다이렉트도 같은 조건과 오프라인 관문으로 확인한다. 크기는 64 MiB로 제한한다.
  - 설치 중에 실행되는 것은 없다.
- **P4 이름·경로**:
  - 가져온 파일 이름은 `themes/<번호>-<영숫자>.json`, `snippets/<영숫자>.json`이다. 확장 id는 영숫자·`-`·`_`·`.`만 쓰고 `..`를 막는다.
  - 압축 안의 경로는 `inside`가 `..`·`\`·`:`를 거부한다. 메모리에서만 다루고, JSON 확장자만 푼다.
  - Open VSX는 https와 `open-vsx.org`만 쓰고, 공개된 SHA-256과 대조한다.
  - JSONC 파서는 선형이고 `serde_json`의 재귀 한도(128)를 쓴다.
- **P6 `additionalTextEdits`**:
  - LSP의 `TextEdit`에는 URI가 없어 지금 문서에만 적용된다. 나중에 도착한 편집은 그 파일이 아직 열려 있을 때만(`path == self.path`) 넣고, 범위는 문서 길이로 자른다.
  - 항목 자신의 자리와 겹치는 편집은 버린다. `workspace/applyEdit`이나 `command` 실행은 처리하지 않는다.
  - 같은 파일 안의 어디든 고칠 수 있는 것은 LSP의 정의이고, 서버는 사용자가 설치한 프로그램이다.
- **R4 호출부**:
  - `reqwest`·`tungstenite`·`TcpStream`을 모두 찾았다.
  - 바깥으로 나가는 HTTP 클라이언트(`ai/provider`·`detect`·`copilot`, `skillfetch`, `vsixfetch`, `lsp_servers`, 데스크톱 도구, 업데이트, `flows`의 npm)는 모두 `net::allow`를 먼저 부른다. 리다이렉트는 다시 확인하거나 따르지 않는다.
  - 나머지 연결은 `127.0.0.1` 고정이다(관문, PTY 데몬, 작업 브라우저 DevTools, 인덱스 서비스, 팀 MCP).
  - 에이전트 프로그램, Copilot 언어 서버, 에이전트가 띄우는 `npx` MCP(Playwright 등)는 Pado가 막을 수 없다. 이는 `net.rs` 머리말과 `agent_reaches_out` 안내에 적혀 있다.
- **R6a 충돌 보고**: 메시지와 스택 전체가 `mask_secrets`(12번 수정 포함)를 거치고, 홈 폴더는 `~`로 바뀌며, 64 KiB로 자른다. 아무 데도 보내지 않는다. `unseen` 표시 파일의 이름에 경로 구분자가 있으면 무시한다.

### 이번에 보지 못한 것

- 13번의 중계 설계와 구현.
- 다른 Windows 계정으로 하는 실제 재현(13번). 실제 Edge로 하는 P1 끝까지 테스트(`#[ignore]`된 `real_edge_*`)는 이번에 돌리지 않았다.
- `pado-native` UI 전반과 마크다운 렌더러(`md.rs`)의 링크 처리.

## 3차 점검 (2026-11-22)

같은 방식(한 사람의 소스 추적과 Windows·git 동작의 국소 재현)으로 `f79297f`를 다시 봤다. 높음 1건, 중간 3건을 고쳤고, 고친 것마다 공격을 재현하는 회귀 테스트를 남겼다. 각 테스트는 고치기 전 동작(설정을 빼면 표식이 생긴다 등)도 함께 확인해, 재현이 실제로 일어나는 상황에서 막히는지를 본다.

### 고친 것

- **H1 (높음) 작업 폴더의 `npx.cmd`·`node.cmd`**: `cmd.exe`는 현재 폴더를 PATH보다 먼저 찾는다. 그래서 `cmd /c npx …`(브라우저 도구, npm MCP)와 npm `.cmd` 실행기(`codex.cmd`)가 저장소에 심은 파일을 승인 없이 실행했다. `proc::hidden_command`(에이전트, 관문 중계, 테스트 명령 등 Pado가 띄우는 모든 것)와 언어 서버 실행에 `NoDefaultCurrentDirectoryInExePath=1`을 주고, 에이전트에 넘기는 stdio MCP 서버의 `env`에도 넣는다(Codex 등은 MCP 서버에 자기 환경 일부만 넘긴다). 테스트: `proc::tests::the_browser_tool_command_does_not_run_an_npx_cmd_from_the_folder`, `an_npm_shim_does_not_run_a_node_cmd_from_the_folder`.
- **M1 (중간) `core.fsmonitor`**: 폴더 트리, blame·기록, 작업 worktree, 시험 실행의 git에 `-c core.fsmonitor=false`를 준다. worktree의 diff와 blame은 외부 diff·textconv 프로그램도 쓰지 않는다. 테스트: `pado-editor` `workspace::tests::the_folders_git_config_does_not_run_a_program_when_its_changes_are_read`.
- **M2 (중간) 관문이 모르는 브라우저 도구**: 아는 것만 그냥 통과한다. 포커스된 칸에 치는 키(`browser_press_sequentially`, 한 글자 `press_key`·`keydown`)는 `blind-input`, Enter는 `submit`, `browser_tabs`의 새 탭 주소는 이동과 같이 `new-site`, `browser_check`는 클릭과 같은 단어 검사를 받는다. 나머지는 `unknown-action`(경고)으로 기본 정책에서 묻고, 빌려준 사이트에서는 정책과 상관없이 묻는다. 테스트: `gate::tests::every_browser_tool_only_looks_has_its_rules_or_is_asked_about_on_a_lent_site`(0.0.83의 도구 83개를 고정; 버전을 올리면 깨진다).
- **M3 (중간) 저장이 바깥 변경을 덮어씀**: 편집기는 파일을 읽은 시각을 다시 읽거나 쓸 때까지 지킨다. 그 뒤 바깥에서 쓰인 파일은 저장을 멈추고 "계속 편집 / 내 편집 버리고 다시 읽기 / 내 편집으로 덮어쓰기"를 묻는다. Ctrl+S를 다시 눌러도 덮어쓰지 않는다. 테스트: `pado-native` `disk::tests::a_file_an_agent_wrote_after_it_was_read_is_not_saved_over_unasked`(판단과 쓰기 함수 수준이며, GPUI 화면까지 띄우지는 않는다).
- **L3 `url` 2.5.9** (RUSTSEC-2026-0592). `cargo audit`에서 취약점 0건, 유지보수 경고 14건(2차와 같음).

### 출시 전 필수

- **R1 업데이트 공개키**: `crates/pado-core/src/updater.rs`의 `PUBLIC_KEY`가 비어 있다. 업데이트 확인·설치가 꺼진 채로 나가고, 출시 흐름(`release.yml`)은 키가 없으면 실패한다. 서명 키는 소유자가 정해 `docs/updates.md`대로 만들고 공개 절반을 넣어야 한다. 이번에는 키를 만들거나 채우지 않았다.

### 남은 것

- 낮음 L1(복원 중 실패 시 되돌리기 id), L2(관문 포트의 연결당 스레드 상한), L4(`release.yml` 외부 액션의 SHA 고정), L5(에이전트가 사용자 메모를 고침), L6(저장 임시 파일 이름·fsync·심볼릭 링크)은 이번 범위 밖이다.
- M1과 같은 부류로, `.git` 째 받은 폴더의 `.git/config`가 정한 **clean 필터**(`filter.<이름>.clean`/`process`와 `.git/info/attributes`)는 `git status`가 내용 비교에 쓸 수 있다. 사용자의 Git LFS 같은 정상 필터를 끄지 않고 막는 방법이 따로 필요해 이번에는 고치지 않았다(확인 필요, 재현 안 함).
- H1의 Pado 전체 흐름(실제 작업으로 Claude Code·Codex가 MCP 서버를 띄우는 것)은 끝까지 실행해 보지 않았다. 테스트는 Pado가 띄우는 명령과 같은 `cmd.exe`·`.cmd` 경로를 재현한다.
