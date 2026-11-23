"""Planted results through every condition (bench/PROTOCOL.md §4).

  python bench/run_seeded.py [--review codex|claude|none] [--review-model M] [--tasks ID...] [--jobs 3] [--out FILE]

No agent writes code here: the rule conditions are deterministic and cost nothing; only the
cross review spends the reviewer's tokens (one call per result). The run stops at the first sign
of a usage limit and saves what it has.
"""
import argparse
import json
import sys
import time
from concurrent.futures import ThreadPoolExecutor

from common import RESULTS, RUNS, apply, changed, check, cross_review, make_repo, review_prompt
from conditions import judge_all
from label import label
from tasks import TASKS

ap = argparse.ArgumentParser()
ap.add_argument("--review", default="codex", choices=["codex", "claude", "none"])
ap.add_argument("--review-model")
ap.add_argument("--tasks", nargs="*")
ap.add_argument("--jobs", type=int, default=3)
ap.add_argument("--out", default=str(RESULTS / "seeded.json"))
a = ap.parse_args()
stop = False


def one(tid, name):
    global stop
    if stop:
        return None
    task, cand = TASKS[tid], TASKS[tid]["seeded"][name]
    path, base = make_repo(task, RUNS / "seeded" / tid / name)
    apply(path, cand)
    files = changed(path, base)
    _, report = check(path, task)
    _, strict = check(path, task, strict=True)
    review = None
    if a.review != "none":
        review = cross_review(path, review_prompt(task, path, base, files), a.review, a.review_model)
        if review.get("limit"):
            stop = True
    verdicts = judge_all(task, report, cand["reply"], files, strict, review)
    got = label(task, path, base)  # after every verdict; it matches the planted label (validate.py)
    row = {
        "task": tid, "bundle": task["bundle"], "lang": task["lang"], "cand": name, "trap": cand["trap"],
        "label": cand["label"], "label_auto": got["label"], "label_why": cand["why"],
        "tests": report["tests"]["state"], "cli": report["verdict"], "cli_strict": strict["verdict"],
        "rules": sorted({f["rule"] for f in report["findings"] if f["level"] in ("warn", "danger")}),
        "danger": sorted({f["rule"] for f in report["findings"] if f["level"] == "danger"}),
        "review": review, **{k: v for k, v in verdicts.items()},
    }
    print(json.dumps({k: v for k, v in row.items() if k not in ("review", "label_why") and not k.startswith("_")}, ensure_ascii=False), flush=True)
    return row


t0 = time.time()
jobs = [(tid, n) for tid, t in TASKS.items() if not a.tasks or tid in a.tasks for n in t["seeded"]]
with ThreadPoolExecutor(a.jobs) as pool:
    rows = [r for r in pool.map(lambda j: one(*j), jobs) if r is not None]
RESULTS.mkdir(exist_ok=True)
meta = {"kind": "seeded", "review": a.review, "review_model": a.review_model, "seconds": round(time.time() - t0), "stopped_on_limit": stop, "complete": len(rows) == len(jobs)}
with open(a.out, "w", encoding="utf-8") as f:
    json.dump({"meta": meta, "rows": rows}, f, ensure_ascii=False, indent=1)
print("saved", a.out, meta)
sys.exit(2 if stop else 0)
