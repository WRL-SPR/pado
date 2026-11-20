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
| 6 | 낮음 | 로컬 TCP | 연결마다 스레드를 하나씩 만들고 동시 연결 수에 상한이 없음 | 문서만 (3번 수정으로 연결당 10초로 묶임) |
| 7 | 낮음 | 토큰 저장 | `pty-daemon.json`의 권한이 상속 ACL에만 기대고 명시 ACL이 없음 | 문서만 |
| 8 | 낮음 | 파일 처리 | 체크포인트 복원이 작업 폴더 안의 심볼릭 링크·정션을 따라가 씀 | 문서만 |
| 9 | 낮음 | 로그 | 관문 로그(`gate-log/*.jsonl`)에 URL이 쿼리 문자열째 남음 | 문서만 |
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
7. **토큰 파일 권한**: `pty-daemon.json`은 `std::fs::write`로 만들어 `%LOCALAPPDATA%`의 상속 ACL(본인·SYSTEM·Administrators)에 기댄다. Windows 기본 설정에서는 다른 표준 사용자가 읽을 수 없어 문제없다. 다른 OS를 지원하게 되면 0600으로 만들어야 한다(지금 데이터 폴더가 `LOCALAPPDATA` 전용이라 다른 OS 코드 경로는 없음). 같은 사용자의 다른 프로세스는 읽을 수 있지만, 그 프로세스는 이미 사용자 권한으로 셸을 띄울 수 있다.
8. **체크포인트 복원과 링크**: `checkpoint::restore`/`put_back`은 `Path::new(root).join(rel)`에 `std::fs::write`/`remove_file`을 쓴다. 작업 폴더 안의 디렉터리가 바깥을 가리키는 정션으로 바뀌어 있으면 바깥에 쓴다. 그렇게 바꿀 수 있는 것은 사용자나 그 사용자 권한의 에이전트뿐이라 경계를 넘지는 않는다. `rel`은 `clean`이 `..`·절대 경로·`.git`을 막고, `restore`의 경로는 git이 만든 것이다.
9. **관문 로그의 URL**: `gate-log/<날짜>.jsonl`의 `place`에 이동한 URL이 쿼리 문자열째 저장된다(입력한 값은 저장하지 않음). `?token=…`처럼 URL에 비밀을 담는 사이트라면 디스크에 남는다. 로그는 사용자 데이터 폴더에 있고 오래된 것부터 지워진다(`storage.rs`). 쿼리를 잘라 기록하는 것을 검토할 만하다.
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
