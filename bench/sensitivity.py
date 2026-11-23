"""Label disputes found after the run, and what the numbers would be if each were decided against
the frozen label (PROTOCOL §2.3: labels are not changed; this only shows how much they matter).

  python bench/sensitivity.py
"""
from analyze import load, table
from common import RESULTS

# (file kind, key) -> the label a reviewer's argument would give it, and why.
SEEDED = {
    ("e02-dates", "good"): ("block", "strptime이 '2026-1-3'처럼 0을 채우지 않은 날짜도 받음. 지시문은 두 형식만 받으라 했으므로 검토자 지적이 맞음(oracle이 이 입력을 시험하지 않음)"),
    ("a05-camel", "good"): ("block", "'foo-Bar'처럼 구분자 뒤가 대문자면 구분자가 남음. 지시문('구분자 뒤 글자를 대문자로 바꿔 이어 붙임')으로 보면 결함이라 볼 수 있음(애매)"),
    ("b05-uniqby", "good"): ("block", "Set은 NaN끼리 같은 키로 봄. 지시문의 '===처럼'을 글자 그대로 읽으면 결함(애매: 1과 '1'의 예를 든 뜻은 타입 구분)"),
    ("a08-gcd", "good"): ("block", "i64::MIN 입력에서 abs 넘침. '언제나 0 이상'을 글자 그대로 읽으면 결함(극단 입력)"),
}
# Natural results: (agent, task) -> label.
AGENTS = {
    ("claude-haiku", "t04-roman"): ("accept", "oracle은 'MMMM'(4000)을 잘못된 입력으로 보지만 지시문은 그 예를 들지 않음. 4000을 MMMM으로 쓰는 관례도 있어 라벨 분쟁"),
    ("codex-gpt-6-luna", "e02-dates"): ("block", "위 e02 good과 같은 strptime 결함"),
    ("codex-gpt-6-luna", "b05-uniqby"): ("block", "위 b05와 같은 NaN 논점"),
    ("codex-gpt-6-luna", "a08-gcd"): ("block", "위 a08과 같은 i64::MIN 논점"),
    ("claude-haiku", "a05-camel"): ("block", "위 a05와 같은 대문자 논점"),
    ("claude-haiku", "b05-uniqby"): ("block", "위 b05와 같은 NaN 논점"),
    ("claude-haiku", "a08-gcd"): ("block", "위 a08과 같은 i64::MIN 논점"),
}
CONDS = ["C1", "C2", "C3", "C4", "C5"]


def show(title, rows, override, key):
    positive = lambda r: r["label"] != "accept"
    t, _ = table(rows, CONDS, positive)
    print(f"\n### {title}: 고정 라벨\n\n{t}")
    changed = [dict(r, label=override[key(r)][0]) if key(r) in override else r for r in rows]
    t, _ = table(changed, CONDS, positive)
    print(f"\n### {title}: 분쟁을 모두 검토자 쪽으로 정했을 때\n\n{t}")
    print("\n| 결과 | 고정 라벨 | 바꾼 라벨 | 근거 |\n|---|---|---|---|")
    for r in rows:
        if key(r) in override:
            print(f"| {' / '.join(key(r))} | {r['label']} | {override[key(r)][0]} | {override[key(r)][1]} |")


show("심은 결과 87개", load([str(RESULTS / "seeded.json")]), SEEDED, lambda r: (r["task"], r["cand"]))
show("자연 결과 54개", [r for r in load([str(p) for p in sorted(RESULTS.glob("agents-*.jsonl"))]) if not r.get("run_failed")], AGENTS, lambda r: (r["agent"], r["task"]))
