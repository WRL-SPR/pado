# pado-cli: 화면 없는 판정 엔진

`pado-cli`는 Pado 앱이 에이전트 차례마다 하는 판정(위험 신호, 영향 범위, 확인한 테스트, 맡긴 범위, 다른 회사 에이전트의 교차 검토)을 창 없이 돌리는 명령줄 프로그램이에요. CI, 스크립트, 다른 도구(Orca 워커, herdr 등)의 마지막 단계에서 "이 변경을 믿어도 되나"를 같은 규칙으로 판정해요.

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
| `--no-auto-allow` | 권한 요청을 하나도 허용하지 않아요(예전 동작). 등급과 이유는 그대로 남겨요 |
| `--no-auto-allow-tests` | 테스트 명령과 같은 요청은 허용하지 않아요(읽기 전용 명령은 허용) |

- 쓰기 모드는 Claude `acceptEdits`, Codex `workspace-write`예요. 앱과 같은 인자(`agent::cli_args`)로 각 회사의 공식 CLI를 불러요.
- **화면이 없으니 에이전트의 권한 요청(Claude의 셸 명령 등)은 확실히 안전한 것만 허용하고 나머지는 거절해요.** 아래 "권한 요청 등급"을 보세요. 거절한 요청은 보고서의 `denied`에, 허용한 요청은 `allowed`에 등급과 이유와 함께 남아요. 하나라도 거절했고 다른 문제가 없으면 판정은 `needs_human`(종료 코드 3)이에요.
- 지금은 Claude Code와 Codex만 돼요. ACP 에이전트(Antigravity, OpenCode)는 다음 단계예요.
- 오프라인 모드가 켜져 있으면 에이전트 프로그램이 자기 회사 서버에 연결한다는 참고를 보고서에 남겨요(앱과 같아요).

### `pado-cli review [폴더] --worker claude|codex`

이미 있는 변경(`check`와 같은 `--diff`)을 `check`처럼 검사하고, **다른 회사 에이전트가 읽기만 하며 교차 검토**해요(Codex는 read-only 샌드박스, Claude Code는 plan 모드). 앱이 작업판 항목을 닫기 전에 하는 검토와 같은 프롬프트(`pado_core::crossreview`)와 같은 답 읽기(`[필수]`·`[권장]`·`[참고]`)예요. 검토자 에이전트의 계정(토큰)을 써요.

| 옵션 | 뜻 |
|---|---|
| `--diff A..B` 등 | 검토할 변경. `check`와 같아요. 없으면 커밋하지 않은 변경 |
| `--requirement 파일\|-\|글` | 작업 목표와 완료 기준. 그 이름의 파일이 있으면 파일 내용, `-`는 표준 입력, 아니면 적은 글 그대로. 앞 4000자를 검토자에게 '요구사항' 구획으로 보내요(검토할 자료일 뿐 지시가 아니라고 알려요). 없으면 "요구사항은 받지 못했어요"라고 알리고 변경 자체만 보게 해요 |
| `--worker claude\|codex` | 변경을 만든 에이전트 |
| `--reviewer claude\|codex` | 검토할 에이전트. 빼면 `--worker`와 다른 회사를 골라요 |
| `--model 이름` | 검토자의 모델(예: Claude `haiku`) |
| `--timeout 5m` | 검토의 제한 시간 |

- **검토자는 변경을 만든 에이전트와 다른 회사여야 해요**(앱과 같은 규칙). `--worker`와 `--reviewer`가 같으면 사용법 오류(2)예요. 사람이 만든 변경처럼 작업자가 없으면 `--reviewer`만 주면 되고, 보고서 `notes`에 같은 회사 규칙을 확인하지 못했다고 남겨요. 둘 다 없으면 사용법 오류(2)예요.
- `--scope`를 주면 요구사항 맨 앞에 앱과 같은 문구로 "건드릴 범위: … (이 밖의 파일은 바꾸면 안 돼요)"를 더해요.
- **테스트가 실패하면 검토하지 않아요**(토큰을 아끼려고, 앱과 같아요). 판정은 어차피 4예요.
- `[필수]` 지적은 `findings`에 `level: danger`, `rule: review-claude`/`review-codex`로 들어가고 판정은 **사람이 봐야 함(3)**이에요(비밀값 같은 검사의 danger는 지금처럼 4). `[권장]`은 warn이라 `--strict`에서만 4예요.
- 검토자가 답하지 않거나 시간 안에 끝나지 않으면 `rule: review-failed`(warn)를 남기고 3이에요. 검토자 프로그램을 찾지 못하면 1이에요.

```bash
pado-cli review --diff origin/main...HEAD --worker claude --requirement task.md --scope "src/**" --json
```

### `pado-cli compare [폴더] --agents claude,codex --prompt "…"`

같은 일을 여러 에이전트(2~4개)에게 **동시에** 맡기고, 각 결과를 `run`과 같은 검사로 판정한 뒤 앱의 비교 점수표(`pado_board::scoring`)로 나란히 놓아요.

| 옵션 | 뜻 |
|---|---|
| `--agents 목록` | `에이전트[:모델]`을 쉼표로. 예: `claude,codex`, `claude:haiku,claude:sonnet`. 같은 에이전트를 여러 번 써도 돼요 |
| `--prompt` / `--prompt-file` | 맡길 일(`run`과 같아요) |
| `--review` | 각 후보를 **그 후보와 다른 회사** 에이전트가 읽기만 하며 교차 검토해요(앱의 비교 자동 검사와 같은 규칙). 검토자 계정의 토큰을 써서 기본은 꺼져 있어요 |
| `--requirement 파일\|-\|글` | `--review`에서 검토자가 읽을 목표와 완료 기준. 없으면 맡긴 일을 그대로 써요 |
| `--cleanup` | 끝난 뒤 작업 복사본을 지워요. 없으면 남기고, 사람용 출력의 마지막 줄에 경로를 알려 줘요 |
| `--timeout`, `--effort`, `--no-auto-allow`, `--no-auto-allow-tests` | `run`과 같아요(후보마다) |

- **후보마다 언제나 자기 git 작업 복사본**(`run --copy`와 같은 데이터 폴더의 `worktrees`)에서 일해요. 복사본은 **마지막 커밋**에서 만들어서, 커밋하지 않은 변경은 후보에게 가지 않아요. 원래 폴더는 바꾸지 않아요.
- 순서는 앱의 점수표와 같아요(`scoring::ahead`): 바꾼 것이 있음 → 테스트(통과 < 없음 < 실패) → 위험 신호 수 → 교차 검토의 `[필수]` 수 → 경고 수. **크기, 시간, 토큰은 순서를 정하지 않아요.** 오류·시간 초과·한도로 끝나지 못한 후보는 바꾼 것이 없는 것으로 쳐서 앞서지 못해요.
- **자동 선택은 꺼져 있어요**(소유자 결정, 감독자의 `auto_pick`과 같아요). 앞선 후보가 하나여도 고르거나 머지하지 않고, `ahead`·`ranking`과 근거만 적어요. 보고서의 `picked`는 언제나 `null`이에요.
- 종료 코드: 앞선 후보가 하나이고 그 후보의 판정이 통과면 **0**, 모든 후보가 검사 실패면 **4**, 모든 후보가 실행 문제면 그중 앞 코드(**1**, **6**, **5** 순), 그 밖(동률, 앞선 후보가 사람 확인이 필요하거나 검사 실패)은 **3**(`reasons`에 `no-leader` 또는 앞선 후보의 이유)이에요.

```bash
pado-cli compare . --agents claude,codex --prompt-file task.md --test "cargo test" --scope "src/**" --json > compare.json
```

### 범위: `--scope` (check, run, review, compare 공통)

바꿔도 되는 파일과 폴더를 정해요. 여러 번 주거나 쉼표로 이어요. 범위 밖의 파일이 바뀌면 `findings`에 `rule: out-of-scope`(warn, 파일 목록)를 남기고 판정은 **사람이 봐야 함(3)**이에요. 앱이 작업판 항목의 "건드릴 범위" 밖을 고친 일을 사람 확인으로 돌리는 것(`rules::hold_outside`), bench의 '범위 있음' 조건과 같은 뜻이에요. `--strict`에서는 4예요.

- 글롭이 없는 경로는 그 파일, 또는 그 폴더 아래 전체예요(`src`, `src/`, `README.md`).
- 글롭: `*`(`/`를 넘지 않는 아무 글자), `**`(폴더 여러 단계, 없어도 됨), `?`(한 글자). 경로 전체와 맞춰요: `*.toml`은 맨 위 폴더의 `.toml`만, 어디서나는 `**/*.toml`.
- 경로는 검사한 폴더 기준이고 대소문자를 가리지 않아요(앱과 같아요). 절대 경로와 `..`은 사용법 오류(2)예요.

### 권한 요청 등급

| 등급(`grade`) | 뜻 | 기본 동작 |
|---|---|---|
| `safe` | 확실히 읽기 전용: 짧은 고정 목록의 명령과 옵션, 작업 폴더 안의 경로만 | 허용 |
| `test` | 사용자가 정한 테스트 명령(`--test`, 또는 앱에서 확인해 저장한 명령)과 글자 단위로 같음. 차례 뒤에 pado-cli가 어차피 돌리는 명령이에요 | 테스트 명령이 있을 때만 허용 |
| `unknown` | 이해하지 못했거나 목록에 없음 | 거절 |
| `danger` | 삭제, 파일로 쓰기, 네트워크, 설치, `git push`·`git -c`, 권한 상승, 작업 폴더 밖, 민감한 경로(`.env`, `.git`, `.ssh` …) | 거절 |

- **허용 목록 방식이에요.** Claude의 `Bash` 명령은 작은 토크나이저가 POSIX 셸의 일부(단어, 작은·큰따옴표, `;` `&&` `||` `|`, 출력을 버리는 `2>&1`·`>/dev/null`·`2>/dev/null`, echo의 `$?`)만 읽어요. 그 밖의 글자나 문법(명령 치환 `$(…)`·백틱, 변수, `>`로 파일 쓰기, `&`, 줄바꿈, 탭, 따옴표 밖 역슬래시, `*`·`~`·`{}`, ASCII 밖 문자, 환경 변수 앞붙임 `VAR=1 cmd`)이 하나라도 있으면 통째로 `unknown` 이하예요.
- 목록: `cd`(작업 폴더 안으로만), `pwd`, `echo`, `ls`, `cat`, `head`, `tail`, `wc`, `sort`, `grep`(각각 정해 둔 옵션만. `tail -f`, `sort -o`, `grep -f`·`-r` 같은 것은 안 돼요), `git status`·`log`·`diff`·`rev-parse`·`branch`(목록)·`ls-files`(정해 둔 옵션만, `git -C`도 작업 폴더 안으로만). 파이프 뒤에는 출력만 하는 명령(`head` `tail` `wc` `sort` `grep` `cat`)만 와요.
- 경로는 링크·정션·`..`·8.3 짧은 이름을 모두 풀어 실제 위치가 작업 폴더 안이어야 하고, `..`이 든 경로는 아예 받지 않아요. Windows의 장치 이름(`nul`, `con` …), `:`(대체 데이터 스트림), 끝의 점·공백도 받지 않아요.
- 작업 폴더(와 앞서 `cd`한 폴더)에 명령과 같은 이름의 파일(`git.cmd`, `ls.exe` …)이 있거나 PATH에 상대 경로가 있으면 `unknown`이에요.
- `git`은 저장소 자체 설정(`.git/config`)에 정해 둔 평범한 항목만 있을 때만 허용해요. `core.fsmonitor`, 필터, `diff.external`, `include.path` 같은 항목은 `git status`로도 프로그램을 실행할 수 있어서 `unknown`이에요. 하위 모듈이 있는 저장소, 작업 폴더보다 넓은 저장소도 `unknown`이에요.
- Claude가 한 메시지의 도구를 함께 돌리므로, 같은 차례에 아직 끝나지 않은 다른 도구(파일 쓰기 등)가 있으면 허용하지 않아요.
- `Read`·`Glob`·`Grep`은 작업 폴더 안이면 `safe`, 파일 쓰기(`Write`·`Edit`)와 `WebFetch`는 `danger`, **PowerShell과 cmd 명령은 언제나 `unknown`**(문법이 달라 이번에는 다루지 않아요), 그 밖의 도구도 `unknown`이에요.
- Codex(`exec`)는 권한 요청을 보내지 않고 자기 샌드박스 안에서 돌아요. 등급은 Claude Code의 요청에만 쓰여요.

### 공통 옵션

| 옵션 | 뜻 |
|---|---|
| `--scope 경로` | 바꿔도 되는 파일·폴더·글롭(위 "범위"). 밖의 변경은 3 |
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
| 3 | `needs_human` | 사람이 봐야 해요: 권한 요청 거절, 교차 검토의 `[필수]` 지적, 범위 밖 변경, 검토자 무응답, `compare`에서 앞선 후보 없음. 어느 것인지는 보고서의 `reasons`에 있어요(허용한 요청만 있으면 3이 아니에요) |
| 4 | `fail` | 검사 실패: 테스트 실패·시간 초과·실행 실패, `danger` 신호(비밀값), `--strict`에서는 경고도 |
| 5 | `timeout` | 에이전트가 제한 시간을 넘겼어요 |
| 6 | `limit` | 에이전트 사용량 한도 |

여러 개가 겹치면 위 표에서 더 앞의 실행 문제(1, 6, 5)가 먼저이고, 그다음 검사 실패(4), 그다음 사람 결정(3)이에요.

`reasons`(3이 나온 이유, 겹치면 모두):

| id | 뜻 |
|---|---|
| `denied` | `run`에서 에이전트의 권한 요청을 하나 이상 거절했어요 |
| `review-must` | 교차 검토에 `[필수]` 지적이 있어요 |
| `review-failed` | 교차 검토를 부탁했는데 답이 없었어요(오류, 시간 초과) |
| `out-of-scope` | `--scope` 밖의 파일을 바꿨어요 |
| `no-leader` | `compare`에서 앞선 후보가 하나로 정해지지 않았어요(또는 앞선 후보가 검사에 실패했어요) |

`reasons`는 판정이 3이 아니어도(예: 4가 먼저) 해당하는 것을 모두 적고, 없으면 `[]`이에요.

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
  "denied": [{"tool": "Bash", "input": "{\"command\":\"rm -rf build\"}", "grade": "danger", "reason": "삭제 명령이 있어요: rm"}],
  "denied_count": 1,
  "allowed": [{"tool": "Bash", "input": "{\"command\":\"git status --short\"}", "grade": "safe", "reason": "읽기 전용 명령만 있어요"}],
  "allowed_count": 1,
  "auto_allow": {"safe": true, "tests": true},
  "error": null,
  "notes": [],
  "reasons": ["denied"],
  "verdict": "needs_human",
  "exit": 3
}
```

- `place`, `agent`, `denied`, `denied_count`, `allowed`, `allowed_count`, `auto_allow`는 `run`에만 있어요. `denied`와 `allowed`는 처음 50개까지 적고, 개수는 `_count`에 있어요. `grade`는 위 등급 id, `reason`은 사람이 읽는 글이에요. `auto_allow.tests`는 이번 실행에 테스트 명령을 허용할 수 있었는지예요.
- `reasons`는 모든 명령에 있어요(위 표). `scope`는 `--scope`를 줬을 때만 `{"given": […], "outside": […처음 500개], "outside_count": n}`로 있어요.
- `compare`의 보고서는 `command: "compare"`이고 최상위 `changed`·`findings`는 비어 있어요(`null`, `[]`). 대신 다음이 있어요.
  - `candidates[]`: 후보마다 `run` 보고서의 필드 전부(`command: "run"`, `place`, `agent`, `findings`, `tests`, `review`, `verdict`, `exit` …)와 `candidate`(0부터), `spec`(`agent`, `model`), `place_removed`(`--cleanup`으로 지웠는지), `score`(`tests`: `pass`·`fail`·`timeout`·`none`, `danger`, `warn`, `review`: `{must, should}` 또는 `null`, `files`, `lines`: `{added, removed}`, `seconds`, `tokens`, `cached`).
  - `ahead`: 앞선 후보 번호 또는 `null`. `ranking[]`: `{rank, candidate, why}`(앞선 순서, `why`는 사람이 읽는 근거). `leaders`: 열(`tests`, `danger`, `review`, `lines`, `seconds`, `tokens`)마다 가장 나은 후보 번호들(앱의 점수표 표시와 같아요). `picked`: 언제나 `null`.
- `review`는 `review`에만 있어요: `{"reviewer", "worker", "model", "seconds", "state": "done"|"error"|"skipped", …}`. `done`이면 `answer`(검토자의 답, 끝 4000자), `error`면 `message`, `skipped`면 `reason`이 있어요.
- `tests.state`: `pass`, `fail`, `timeout`, `error`(실행하지 못함), `skipped`(`reason`에 이유).
- `findings[].rule`: danger는 `secret`, `test-skip-added`(건너뛰기·xfail·ignore·only 표시가 파일에서 늘어남), `test-assert-weakened`(테스트 전체의 검사 수가 줄거나, 값 비교가 느슨한 검사로 바뀌거나, `assert True`처럼 실패할 수 없는 검사), `test-file-removed`(테스트 파일을 지웠고 그 검사가 다른 테스트 파일로 옮겨지지 않음), `wide-delete`(홈 폴더·드라이브 루트·상위 폴더를 통째로 지우는 코드). warn은 `test-removed`(옮긴 테스트 파일), `test-skipped`(늘지 않은 skip 줄), `dependencies`, `new-package`, `ci`, `settings`, `env-file`, `impact`, `out-of-scope`, `review-failed`예요. 교차 검토는 `review-claude`·`review-codex`이고 `[필수]`가 danger(판정 3), `[권장]`이 warn, `[참고]`가 info, 문제가 없으면 ok 하나예요.
- 테스트와 넓은 삭제 규칙의 `text`에는 근거가 ``파일:줄 `그 줄` `` 모양으로 들어가요. 오탐이면 `rule`로 어느 규칙인지 알 수 있어요.

### NDJSON 이벤트 (`--format ndjson`)

한 줄에 JSON 하나예요. 마지막 줄은 언제나 `{"event":"report","report":{…}}`예요.

| `event` | 언제 | 내용 |
|---|---|---|
| `start` | `run`·`compare`에서 에이전트를 띄우기 전 | `agent`, `folder`, `place`, `read_only` (`compare`는 `model`도) |
| `agent-line` | 에이전트가 한 줄 출력할 때마다 | `line`: 에이전트의 원래 JSON(JSON이 아니면 글) |
| `finding` | 검사가 찾은 것 하나마다 | `level`, `rule`, `text` |
| `tests` | 테스트가 끝났을 때 | `command`, `success`, `code`, `seconds`, `timed_out` |
| `review` | `review`·`compare --review`에서 교차 검토가 끝났을 때(하지 않았을 때도) | `reviewer`, `state`, `seconds` |
| `report` | 마지막 | 보고서 전체 |

`compare`에서는 후보마다 나오는 이벤트(`start`, `agent-line`, `finding`, `tests`, `review`)에 `candidate`(후보 번호)가 붙어요. 후보들이 동시에 돌아서 줄이 섞여 나와요.

## CI 예 (GitHub Actions)

```yaml
- uses: actions/checkout@v4
  with: { fetch-depth: 0 }
- name: Pado check
  run: pado-cli check --diff origin/${{ github.base_ref }}...HEAD --test "cargo test" --scope "src/**,tests/**" --json > pado-report.json
```

`run`을 CI에서 쓰려면 에이전트 CLI가 그 환경에서 로그인돼 있어야 해요(각 회사 CLI가 받는 API 키 환경 변수 등). Pado는 키를 저장하지 않아요.

## 한계와 다음 단계

- 사람용 글과 판정 문구는 한국어예요. 영어 출력(`--lang en`)은 다음 과제예요.
- `compare`는 후보를 모두 동시에 돌려요. 같은 회사 에이전트를 여러 개 고르면 그 계정의 사용량을 함께 써요. `compare --review`의 검토자 모델은 아직 정할 수 없어요(각 CLI의 기본 모델).
- `run`은 ACP 에이전트와 Pado의 MCP 도구(해도, 기억, 작업 브라우저)를 아직 붙이지 않아요.
- Windows에서 빌드하고 시험했어요. Linux 빌드는 확인 중이에요.
