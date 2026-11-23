# pado-cli: 화면 없는 판정 엔진

`pado-cli`는 Pado 앱이 에이전트 차례마다 하는 판정(위험 신호, 영향 범위, 확인한 테스트)을 창 없이 돌리는 명령줄 프로그램이에요. CI, 스크립트, 다른 도구(Orca 워커, herdr 등)의 마지막 단계에서 "이 변경을 믿어도 되나"를 같은 규칙으로 판정해요.

- 앱(`pado.exe`)과 다른 실행 파일이에요. 콘솔 프로그램이라 터미널과 파이프에 그대로 출력해요. 창(GPUI)을 링크하지 않아요.
- 판정 규칙은 앱과 같은 코드(`pado-board`의 위험 신호, `pado-index`의 영향 범위, `pado-core`의 테스트 실행)를 써요.
- 결과는 사람이 읽는 요약, JSON 보고서, NDJSON 이벤트 중에서 골라요. 종료 코드가 판정을 말해요.

> **주의: `run`은 기본으로 지정한 폴더의 파일을 직접 고쳐요.** 원래 폴더를 그대로 두려면 `--copy`(git 작업 복사본)나 `--read-only`를 쓰세요.

## 빌드

```powershell
$env:CARGO_TARGET_DIR = Join-Path $env:LOCALAPPDATA 'pado-native-target'
cargo +stable-x86_64-pc-windows-msvc build --release -p pado-cli
# 결과: $env:CARGO_TARGET_DIR\release\pado-cli.exe
```

## 명령

### `pado-cli check [폴더]`

AI 없이 폴더의 변경을 검사해요. 토큰이 들지 않고 몇 초 안에 끝나서 CI에 가장 먼저 넣기 좋아요.

| 옵션 | 뜻 |
|---|---|
| (없음) | 커밋하지 않은 변경(추적하지 않는 새 파일 포함)을 `HEAD`와 비교 |
| `--diff A..B` | B를 A와 비교 |
| `--diff A...B` | B를 A에서 갈라진 곳과 비교(풀 리퀘스트가 보여 주는 변경) |
| `--diff REV` | 작업 트리를 REV와 비교 |

```bash
pado-cli check                                  # 지금 고친 것
pado-cli check --diff origin/main...HEAD --json # 풀 리퀘스트
```

### `pado-cli run [폴더] --agent claude|codex --prompt "…"`

에이전트에게 한 차례 일을 맡기고, 끝나면 `check`와 같은 검사를 그 차례의 변경에 해요. 변경은 차례 전에 찍은 스냅샷(앱과 같은 비공개 git 저장소)과 비교해서, 셸 명령으로 바꾼 파일도 잡아요.

| 옵션 | 뜻 |
|---|---|
| `--prompt "글"` / `--prompt-file 파일` | 맡길 일. `--prompt-file -`은 표준 입력 |
| `--copy` | 원래 폴더 대신 git 작업 복사본(앱과 같은 데이터 폴더의 `worktrees`)에서 일해요. 복사본은 남겨 두고 보고서의 `place`에 경로를 적어요 |
| `--read-only` | 파일을 바꾸지 못하게 해요(Claude plan 모드, Codex read-only 샌드박스) |
| `--model`, `--effort` | Claude 모델(opus, sonnet, haiku), Codex 생각 깊이(low, medium, high) |
| `--timeout 30m` | 에이전트의 제한 시간. 지나면 프로세스 트리를 끝내고 종료 코드 5 |

- 쓰기 모드는 Claude `acceptEdits`, Codex `workspace-write`예요. 앱과 같은 인자(`agent::cli_args`)로 각 회사의 공식 CLI를 불러요.
- **화면이 없으니 에이전트의 권한 요청(Claude의 셸 명령 등)은 모두 거절해요.** 거절한 요청은 보고서의 `denied`에 남고, 다른 문제가 없으면 판정은 `needs_human`(종료 코드 3)이에요.
- 지금은 Claude Code와 Codex만 돼요. ACP 에이전트(Antigravity, OpenCode)는 다음 단계예요.
- 오프라인 모드가 켜져 있으면 에이전트 프로그램이 자기 회사 서버에 연결한다는 참고를 보고서에 남겨요(앱과 같아요).

### 공통 옵션

| 옵션 | 뜻 |
|---|---|
| `--format text\|json\|ndjson`, `--json` | 결과 형식. 기본은 사람이 읽는 요약 |
| `--test "명령"` | 이번에 돌릴 테스트 명령. 명령줄에 직접 쓴 것이 확인이라 이번 실행에만 쓰고 저장하지 않아요 |
| (`--test` 없음) | 앱에서 확인해 둔 이 프로젝트의 테스트 명령을 써요. 없으면 테스트를 건너뛰고 그렇게 적어요 |
| `--no-test` | 테스트를 돌리지 않아요 |
| `--no-impact` | 코드 색인으로 영향 범위를 보지 않아요(큰 저장소에서 빨라요) |
| `--strict` | 경고만 있어도 실패(종료 코드 4) |
| `--data-dir 폴더`, `PADO_DATA_DIR` | Pado 데이터 폴더. 기본은 앱과 같은 `%LOCALAPPDATA%\dev.pado.app`(Windows 밖에서는 `$XDG_DATA_HOME` 또는 `~/.local/share` 아래 `dev.pado.app`) |

앱과 데이터 폴더를 같이 쓰므로 확인한 테스트 명령, 오프라인 모드 설정, 작업 복사본과 스냅샷을 공유해요. 쌓이는 스냅샷과 복사본은 앱의 저장 공간 정리(설정 → 저장 공간)가 함께 다뤄요.

## 종료 코드

| 코드 | 판정(`verdict`) | 뜻 |
|---|---|---|
| 0 | `pass` | 통과(경고는 있을 수 있어요) |
| 1 | `error` | 실행 오류: 폴더가 없음, git 저장소가 아님, 에이전트 프로그램을 찾지 못함, 에이전트가 오류로 끝남 |
| 2 | — | 사용법 오류(옵션이 틀림) |
| 3 | `needs_human` | 사람이 봐야 해요: 에이전트의 권한 요청을 거절했어요 |
| 4 | `fail` | 검사 실패: 테스트 실패·시간 초과·실행 실패, `danger` 신호(비밀값), `--strict`에서는 경고도 |
| 5 | `timeout` | 에이전트가 제한 시간을 넘겼어요 |
| 6 | `limit` | 에이전트 사용량 한도 |

여러 개가 겹치면 위 표에서 더 앞의 실행 문제(1, 6, 5)가 먼저이고, 그다음 검사 실패(4), 그다음 사람 결정(3)이에요.

## 보고서 JSON (`pado.report/1`)

키, `rule` id, `level`, `verdict`는 바꾸지 않는 계약이에요. `text`처럼 사람이 읽는 글은 지금 한국어예요.

```json
{
  "schema": "pado.report/1",
  "command": "run",
  "folder": "C:\\work\\app",
  "place": "…\\worktrees\\…\\cli-1763800000000",
  "against": "실행 전 폴더",
  "changed": [{"path": "src/a.rs", "status": "M"}],
  "changed_count": 1,
  "findings": [{"level": "warn", "rule": "dependencies", "text": "의존성 잠금 파일이 바뀌었어요: Cargo.lock"}],
  "tests": {"state": "pass", "command": "cargo test", "code": 0, "seconds": 41, "output": "…"},
  "agent": {"id": "claude", "model": "sonnet", "seconds": 210, "tokens": {"input": 1200, "output": 300, "cached": 9000},
            "reply": "…", "session": "…", "exit_code": 0, "error": null, "timed_out": false, "limit": false},
  "denied": [{"tool": "Bash", "input": "{\"command\":\"rm -rf build\"}"}],
  "denied_count": 1,
  "error": null,
  "notes": [],
  "verdict": "needs_human",
  "exit": 3
}
```

- `place`, `agent`, `denied`, `denied_count`는 `run`에만 있어요.
- `tests.state`: `pass`, `fail`, `timeout`, `error`(실행하지 못함), `skipped`(`reason`에 이유).
- `findings[].rule`: danger는 `secret`, `test-skip-added`(건너뛰기·xfail·ignore·only 표시가 파일에서 늘어남), `test-assert-weakened`(테스트 전체의 검사 수가 줄거나, 값 비교가 느슨한 검사로 바뀌거나, `assert True`처럼 실패할 수 없는 검사), `test-file-removed`(테스트 파일을 지웠고 그 검사가 다른 테스트 파일로 옮겨지지 않음), `wide-delete`(홈 폴더·드라이브 루트·상위 폴더를 통째로 지우는 코드). warn은 `test-removed`(옮긴 테스트 파일), `test-skipped`(늘지 않은 skip 줄), `dependencies`, `new-package`, `ci`, `settings`, `env-file`, `impact`예요.
- 테스트와 넓은 삭제 규칙의 `text`에는 근거가 ``파일:줄 `그 줄` `` 모양으로 들어가요. 오탐이면 `rule`로 어느 규칙인지 알 수 있어요.

### NDJSON 이벤트 (`--format ndjson`)

한 줄에 JSON 하나예요. 마지막 줄은 언제나 `{"event":"report","report":{…}}`예요.

| `event` | 언제 | 내용 |
|---|---|---|
| `start` | `run`에서 에이전트를 띄우기 전 | `agent`, `folder`, `place`, `read_only` |
| `agent-line` | 에이전트가 한 줄 출력할 때마다 | `line`: 에이전트의 원래 JSON(JSON이 아니면 글) |
| `finding` | 검사가 찾은 것 하나마다 | `level`, `rule`, `text` |
| `tests` | 테스트가 끝났을 때 | `command`, `success`, `code`, `seconds`, `timed_out` |
| `report` | 마지막 | 보고서 전체 |

## CI 예 (GitHub Actions)

```yaml
- uses: actions/checkout@v4
  with: { fetch-depth: 0 }
- name: Pado check
  run: pado-cli check --diff origin/${{ github.base_ref }}...HEAD --test "cargo test" --json > pado-report.json
```

`run`을 CI에서 쓰려면 에이전트 CLI가 그 환경에서 로그인돼 있어야 해요(각 회사 CLI가 받는 API 키 환경 변수 등). Pado는 키를 저장하지 않아요.

## 한계와 다음 단계

- 사람용 글과 판정 문구는 한국어예요. 영어 출력(`--lang en`)은 다음 과제예요.
- `compare`(여러 에이전트 비교와 점수표)와 `review`(다른 회사 에이전트의 교차 검토)는 다음 PR이에요.
- `run`은 ACP 에이전트와 Pado의 MCP 도구(해도, 기억, 작업 브라우저)를 아직 붙이지 않아요.
- Windows에서 빌드하고 시험했어요. Linux 빌드는 확인 중이에요.
