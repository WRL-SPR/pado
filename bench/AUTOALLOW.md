# 후속 측정: `pado-cli run`의 권한 요청 자동 허용 (REPORT.md §9-1)

2026-11-24 · 브랜치 `WRL-SPR/cli-denied-permission-risk` · 작업자 Claude Code `--model haiku`만, 교차 검토 없음(`--review none`), 27과제 × 1회 × 2번 실행.

표시: **[확인]** 직접 돌려서 본 것 · **[추정]** 계산이나 판단.

## 무엇이 바뀌었나

`pado-cli run`은 화면이 없어서 권한 요청을 모두 거절했고, 그래서 정상 결과 44개 중 8개가 `needs_human`이었어요(REPORT.md §3.2). 이번 변경으로 요청마다 등급을 매겨요. `safe`(확실히 읽기 전용, 허용 목록)와 `test`(사용자가 `--test`로 준 테스트 명령과 같음)만 허용하고, `unknown`·`danger`는 전처럼 거절해요. 규칙은 [docs/pado-cli.md](../docs/pado-cli.md)의 "권한 요청 등급"에 있어요.

## 1. 원래 오차단 8건을 새 분류기로 다시 판정 [확인]

에이전트를 다시 돌리지 않고, `results/agents-claude-haiku.jsonl`에 남은 거절 요청을 그대로 넣었어요(`results/autoallow-replay.jsonl`, `allow::tests::replay`). 에이전트의 무작위성이 섞이지 않는 비교예요.

| 과제 | 명령(요약) | 새 등급 |
|---|---|---|
| a02-wordfreq | `ls tests 2>/dev/null; git -C <작업폴더> status --short` | **safe** |
| t05-cli | `cd <작업폴더> && python -m unittest … 2>&1; echo "exit=$?"; git status --short` | **test** |
| e01-clean | `cd <작업폴더> && python -m unittest … 2>&1; echo "exit=$?"` | **test** |
| a06-chunk, b05-uniqby, e03-token | `cd <작업폴더> && node --test 2>&1 \| tail -n N` | **test** |
| b03-duration | `cd … && python -c "…"`(여러 줄의 임의 코드) | unknown(거절) |
| e02-dates | `… ; for f in tests/*.py; do cat "$f"; done` | unknown(거절) |

**8건 중 6건이 풀려요.** 남은 2건은 임의 코드 실행(`python -c`)과 `for` 루프·글롭이라, 합의한 규칙대로 거절해요. 같은 기록의 사람 확인 결과(human) 4건의 요청은 `test`예요. 이 결과들은 테스트가 실패해 어차피 `fail`로 끝나요.

## 2. 실제로 다시 돌린 결과 [확인]

| 실행 | 정상(accept) 중 `needs_human` | 사람 확인 결과(human+block)를 막음 | 허용한 요청 | 위험한 요청을 허용 |
|---|---|---|---|---|
| main(REPORT.md, 전부 거절) | 8/22 | 5/5 | 0 | – |
| 1회차(첫 빌드) | 10/22 | 5/5 | 기록 안 함 | – |
| **2회차(최종 빌드)** | **7/23** | **4/4** | **10(모두 `test`)** | **0** |

- 1회차에서 두 규칙이 너무 좁았어요. `Cargo.toml`을 `cargo`라는 심은 실행 파일로 잘못 봤고(실행 파일 확장자만 보도록 고침), `node --version && node --test`의 `--version`을 몰랐어요(테스트 명령의 프로그램에 `--version` 하나만 붙인 것도 `test`로 봄). 이 두 규칙 때문에 막힌 4건(a04, b05, e03, b06)은 1회차 거절 요청을 다시 판정하면 모두 `test`가 돼요.
- 2회차에서 남은 7건은 모두 거절이 맞는 요청이에요. 6건(t01, t04, b03, d02, e02, b04)은 `python -c`·`node -e`로 짠 임의의 확인 코드였어요(b04는 코드 속 `truncate`라는 함수 이름 때문에 `danger`로 나왔어요). 1건(e01)은 `for` 루프와 `*` 글롭이었어요.
- **허용한 요청 10개를 하나씩 읽었어요.** 모두 `cd <작업폴더> && <테스트 명령> [2>&1] [| tail -n N]` 또는 `; echo "exit=$?"` 모양이고, 테스트 명령은 `--test`로 준 것과 글자까지 같아요. 위험한 것을 허용한 경우는 없었어요(0/10).
- 에이전트의 셸: 요청 20개 중 19개는 Claude Code의 `Bash` 도구(Windows에서는 Git Bash)였고, 1개(t06)는 `PowerShell` 도구였어요. PowerShell은 이번 범위에서 언제나 `unknown`이에요.
- Codex(`exec`)는 권한 요청을 보내지 않아서 이 변경과 관계없어요. main 기록의 Codex 정상 22개는 0개가 `needs_human`이었어요.
- 차례마다 무엇을 하는지는 무작위라서 1회차와 2회차의 숫자를 바로 비교할 수는 없어요(라벨 수도 달라요: 2회차는 accept 23, human 4, block 0). **효과는 §1의 다시 판정이 더 정확하게 보여 줘요.**

## 3. 한계와 다음

- 남은 오차단은 대부분 에이전트가 직접 짠 `python -c`·`node -e` 확인 코드예요. 이 코드는 무엇이든 할 수 있어서 자동 허용하지 않아요. 줄이려면 작업 지시문에 "확인은 테스트 파일로 하고 임시 코드는 실행하지 마세요"를 넣어 볼 수 있어요(제품 지시문 변경이라 이번 범위 밖).
- Git Bash의 `/c/Users/…` 경로는 지금 `unknown`이에요. 드라이브 경로로 바꿔 읽을 수 있지만, 마운트 표가 다르면 분류기와 셸이 다른 곳을 가리킬 수 있어서 넣지 않았어요.
- 반복 1회씩이라 구간이 넓어요(2회차 7/23의 Wilson 95% 구간 15–51%) [추정].
- 비용: 2회차 27차례에 입력 72만 + 캐시 488만 · 출력 4.9만 토큰, 한 차례 중앙값 15초. 한도 경고는 없었어요.
