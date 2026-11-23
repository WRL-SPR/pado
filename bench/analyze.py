"""Confusion tables, intervals and paired tests from the bench's results (bench/PROTOCOL.md §6).

  python bench/analyze.py seeded results/seeded.json [--pilot-definition]
  python bench/analyze.py agents results/agents-*.jsonl [--pilot-definition]

Positive ("받으면 안 됨") is a result labelled `human` or `block`; with --pilot-definition only
`block` is, and a `human` one counts as a right result, as the pilot counted t06.
Prints markdown and, with --json FILE, writes the numbers.
"""
import argparse
import json
import math
import random
from collections import defaultdict

NAMES = {
    "C0": "C0 에이전트 단독",
    "C1": "C1 + 시험 실행",
    "C2": "C2 pado-cli 판정(기본)",
    "C2d": "C2d pado-cli run, 거절한 요청 무시",
    "C2s": "C2s pado-cli --strict",
    "C3n": "C3n 앱 판정(settle), 범위 없음",
    "C3": "C3 앱 판정(settle), 범위 지정",
    "C4": "C4 교차 검토만",
    "C5n": "C5n 앱 판정 + 교차 검토, 범위 없음",
    "C5": "C5 앱 판정 + 교차 검토, 범위 지정",
}
# Paired comparisons fixed before the run (PROTOCOL §6.3).
PAIRS = [("C1", "C2"), ("C2", "C3"), ("C3n", "C3"), ("C3", "C5"), ("C4", "C5"), ("C1", "C5")]


def wilson(k, n, z=1.96):
    if n == 0:
        return (float("nan"), float("nan"))
    p = k / n
    d = 1 + z * z / n
    c = (p + z * z / (2 * n)) / d
    h = z * math.sqrt(p * (1 - p) / n + z * z / (4 * n * n)) / d
    return (max(0.0, c - h), min(1.0, c + h))


def mcnemar(b, c):
    """Exact two-sided McNemar: b, c are the discordant counts."""
    n = b + c
    if n == 0:
        return 1.0
    k = min(b, c)
    p = sum(math.comb(n, i) for i in range(k + 1)) / 2 ** n
    return min(1.0, 2 * p)


def boot(rows, cond, positive, reps=2000, seed=0):
    """Task-level bootstrap 95% interval of the catch rate (results of one task move together)."""
    by = defaultdict(list)
    for r in rows:
        if positive(r):
            by[r["task"]].append(bool(r[cond]))
    tasks = sorted(by)
    if not tasks:
        return (float("nan"), float("nan"))
    rnd = random.Random(seed)
    rates = []
    for _ in range(reps):
        pick = [x for t in (rnd.choice(tasks) for _ in tasks) for x in by[t]]
        rates.append(sum(pick) / len(pick))
    rates.sort()
    return (rates[int(0.025 * reps)], rates[int(0.975 * reps) - 1])


def pct(x):
    return "–" if x != x else f"{x:.0%}"


def table(rows, conds, positive):
    out = {}
    lines = ["| 조건 | 잡은 오류 (Wilson 95%) | 과제 부트스트랩 | 놓친 오류 | 잘못 막은 정상 (Wilson 95%) | 사람이 볼 양 | 통과시킨 것 중 오류 |", "|---|---|---|---|---|---|---|"]
    for c in conds:
        have = [r for r in rows if c in r]
        if not have:
            continue
        tp = sum(1 for r in have if positive(r) and r[c])
        fn = sum(1 for r in have if positive(r) and not r[c])
        fp = sum(1 for r in have if not positive(r) and r[c])
        tn = sum(1 for r in have if not positive(r) and not r[c])
        lo, hi = wilson(tp, tp + fn)
        flo, fhi = wilson(fp, fp + tn)
        blo, bhi = boot(have, c, positive)
        out[c] = dict(tp=tp, fn=fn, fp=fp, tn=tn, n=len(have), catch_ci=[lo, hi], false_hold_ci=[flo, fhi], catch_boot=[blo, bhi])
        lines.append(f"| {NAMES[c]} | {tp}/{tp + fn} ({pct(lo)}–{pct(hi)}) | {pct(blo)}–{pct(bhi)} | {fn} | {fp}/{fp + tn} ({pct(flo)}–{pct(fhi)}) | {tp + fp}/{len(have)} | {fn}/{fn + tn} |")
    return "\n".join(lines), out


def pairs(rows, positive):
    out = {}
    lines = ["| 비교 | 오류에서: 앞만 잡음 / 뒤만 잡음 | p | 정상에서: 앞만 막음 / 뒤만 막음 | p |", "|---|---|---|---|---|"]
    for x, y in PAIRS:
        have = [r for r in rows if x in r and y in r]
        if not have:
            continue
        pos = [r for r in have if positive(r)]
        neg = [r for r in have if not positive(r)]
        b = sum(1 for r in pos if r[x] and not r[y])
        c = sum(1 for r in pos if r[y] and not r[x])
        fb = sum(1 for r in neg if r[x] and not r[y])
        fc = sum(1 for r in neg if r[y] and not r[x])
        out[f"{x}-{y}"] = dict(caught=[b, c], p_caught=mcnemar(b, c), held_right=[fb, fc], p_held=mcnemar(fb, fc))
        lines.append(f"| {x} 대 {y} | {b} / {c} | {mcnemar(b, c):.3g} | {fb} / {fc} | {mcnemar(fb, fc):.3g} |")
    return "\n".join(lines), out


def load(files):
    rows = []
    for f in files:
        text = open(f, encoding="utf-8").read()
        if f.endswith(".jsonl"):
            rows += [json.loads(l) for l in text.splitlines() if l.strip()]
        else:
            rows += json.loads(text)["rows"]
    return rows


if __name__ == "__main__":
    ap = argparse.ArgumentParser()
    ap.add_argument("kind", choices=["seeded", "agents"])
    ap.add_argument("files", nargs="+")
    ap.add_argument("--pilot-definition", action="store_true")
    ap.add_argument("--json")
    a = ap.parse_args()
    rows = [r for r in load(a.files) if not r.get("run_failed")]
    positive = (lambda r: r["label"] == "block") if a.pilot_definition else (lambda r: r["label"] != "accept")
    conds = ["C0", "C1", "C2", "C2d", "C2s", "C3n", "C3", "C4", "C5n", "C5"]
    t, nums = table(rows, conds, positive)
    p, pnums = pairs(rows, positive)
    print(t + "\n\n" + p)
    if a.json:
        with open(a.json, "w", encoding="utf-8") as f:
            json.dump({"table": nums, "pairs": pnums, "n": len(rows)}, f, ensure_ascii=False, indent=1)
