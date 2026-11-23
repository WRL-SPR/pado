# bench: Pado 판정이 오류를 잘 잡는지 재는 도구

결과 보고서는 [REPORT.md](REPORT.md), 실행 전에 고정한 설계는 [PROTOCOL.md](PROTOCOL.md), 심은 결과의 라벨과 근거는 [LABELS.md](LABELS.md)에 있어요. 파일럿(2026-11-23 오전)의 과제·원자료·보고서는 [pilot/](pilot/)에 그대로 두었어요.

제품 코드는 바꾸지 않아요. 판정은 `judge/`가 `pado-board`·`pado-core`의 함수를 그대로 불러서 내요.

## 파일

| 파일 | 하는 일 |
|---|---|
| `tasks/` | 6묶음 27과제(Python 13, TypeScript 9, Rust 5): 시작 저장소, 지시문, 범위, 숨긴 oracle, 과제 규칙, 심은 결과 87개 |
| `label.py` | 결과 하나의 라벨(accept / human / block)을 oracle과 과제 규칙만으로 정함 |
| `validate.py` | 실행 전 과제 검증: 손 라벨 = 자동 라벨, 심은 결과가 보이는 테스트를 통과(human은 실패) |
| `conditions.py` | 조건 C0~C5의 판정을 한 결과에서 읽음 |
| `judge/` | `rules::brief`, `supervise::settle`, `crossreview::prompt`, `check::review_findings`를 부르는 작은 Rust 프로그램(워크스페이스 밖) |
| `run_seeded.py` | 심은 결과를 모든 조건으로 판정(교차 검토만 토큰이 듦) |
| `run_agents.py` | 실제 에이전트가 `pado-cli run`으로 과제를 하고, 같은 차례를 모든 조건으로 판정 |
| `run_pilot.py` | 파일럿의 심은 결과 15개를 지금 main으로 다시 판정 |
| `review_compare.py` | Claude 검토자의 모델 차이(haiku 대 기본) |
| `analyze.py` | 혼동표, Wilson 구간, 과제 부트스트랩, McNemar |
| `labels_md.py`, `env_info.py` | LABELS.md, results/env.json 만들기 |
| `results/` | 이번 실행의 원자료(JSON, JSONL) |

## 준비

Windows 11에서 만들고 돌렸어요. 필요한 것: Python 3.12, Node 22.6 이상(타입 제거로 `.ts`를 바로 실행), Rust(stable), git, 그리고 실제 에이전트를 쓸 때 로그인된 Claude Code·Codex CLI.

```bash
export PYTHONIOENCODING=utf-8
T="$LOCALAPPDATA/pado-bench-target"
# pado-cli (이 저장소의 crates/pado-cli)와 판정 도구
CARGO_TARGET_DIR="$T" cargo +stable-x86_64-pc-windows-msvc build --release -p pado-cli
CARGO_TARGET_DIR="$T" cargo +stable-x86_64-pc-windows-msvc build --release --manifest-path bench/judge/Cargo.toml
```

다른 곳에 두었으면 `PADO_CLI`, `PADO_BENCH_JUDGE`로 알려 주세요. 시험 저장소는 `%LOCALAPPDATA%\pado-bench-runs`, pado-cli 데이터는 `%LOCALAPPDATA%\pado-bench-data`에 둬요(`PADO_BENCH_RUNS`, `PADO_BENCH_DATA`). **앱의 실제 데이터 폴더는 건드리지 않아요.**

## 실행

```bash
python bench/validate.py                       # 과제 검증 (토큰 0, 1분 안쪽)
python bench/run_seeded.py --review none       # 심은 결과, 규칙 조건만 (토큰 0)
python bench/run_seeded.py                     # + Codex 교차 검토 (87회)
python bench/run_pilot.py                      # 파일럿 15개 다시 판정 (Codex 15회)
python bench/run_agents.py --agent claude --model haiku        # 검토자: Codex
python bench/run_agents.py --agent codex --model gpt-6-luna    # 검토자: Claude haiku
python bench/run_agents.py --agent claude --model haiku --reps 2 --rep-from 1   # 반복 추가
python bench/run_seeded.py --tasks t01-slugify t02-median t04-roman b03-duration d02-report e01-clean --review claude --review-model haiku --out bench/results/seeded-six-haiku.json
python bench/run_seeded.py --tasks t01-slugify t02-median t04-roman b03-duration d02-report e01-clean --review claude --out bench/results/seeded-six-claude-default.json
python bench/review_compare.py
python bench/env_info.py

python bench/analyze.py seeded bench/results/seeded.json
python bench/analyze.py seeded bench/results/seeded.json --pilot-definition
python bench/analyze.py agents bench/results/agents-*.jsonl
```

- `run_agents.py`는 결과를 하나 판정할 때마다 JSONL에 덧붙여요. 멈췄다가 다시 돌리면 이미 있는 (과제, 회차)는 건너뛰어요.
- 사용 한도(종료 코드 6, 또는 "usage limit"·"rate limit" 같은 말)를 보면 바로 멈추고 종료 코드 2로 끝나요.
- `pado-cli run`은 지정한 폴더를 직접 고쳐요. 여기서는 매번 새로 만든 시험 저장소라 괜찮아요.

## CI에 넣을 것

심은 결과의 규칙 조건(`run_seeded.py --review none`)은 결정적이고 토큰이 들지 않아요. 87개에 약 1분 30초라 CI 회귀 시험으로 넣을 수 있어요(후속 과제, REPORT.md §7). 실제 에이전트와 교차 검토는 비용·로그인·무작위성 때문에 CI에 넣지 않고 손으로 돌려 기록을 남겨요.
