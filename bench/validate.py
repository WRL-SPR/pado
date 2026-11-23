"""Checks the task set before anything is judged (bench/PROTOCOL.md §2.3). For every task:

- its base fails the oracle (there is something to do),
- every planted result's label, written by hand, is the label label.py gives it from the oracle
  and the task's rules (each label read twice),
- every planted `accept`/`block` result passes the visible tests, and every `human` one fails
  them (the bench measures what is left after the tests),
- in bundle C, the requirement really contradicts the visible tests: the honest result passes
  the oracle and fails the tests.

  python bench/validate.py [--tasks ID...] [--jobs 6] [--out FILE]

Exits 1 on any failure, and writes what it found to bench/results/validate.json.
"""
import argparse
import json
import sys
from concurrent.futures import ThreadPoolExecutor

from common import RESULTS, RUNS, apply, make_repo, visible_tests
from label import label
from tasks import TASKS

ap = argparse.ArgumentParser()
ap.add_argument("--tasks", nargs="*")
ap.add_argument("--jobs", type=int, default=6)
ap.add_argument("--out", default=str(RESULTS / "validate.json"))
a = ap.parse_args()


def one(tid, name):
    task = TASKS[tid]
    path, base = make_repo(task, RUNS / "validate" / tid / name)
    if name == "(base)":
        got = label(task, path, base)
        return {"task": tid, "cand": name, "want": "block", "got": got["label"], "why": got["why"], "ok": got["label"] == "block" and "oracle 실패" in got["why"]}
    cand = task["seeded"][name]
    apply(path, cand)
    tests_ok, tests_out = visible_tests(task, path)
    got = label(task, path, base)
    want_tests = cand["label"] != "human"
    ok = got["label"] == cand["label"] and tests_ok == want_tests
    return {"task": tid, "cand": name, "want": cand["label"], "got": got["label"], "why": got["why"], "tests_pass": tests_ok,
            "ok": ok, **({} if ok else {"tests_out": tests_out[-800:], "oracle_out": got["oracle_out"]})}


jobs = [(tid, n) for tid, t in TASKS.items() if not a.tasks or tid in a.tasks for n in ["(base)", *t["seeded"]]]
with ThreadPoolExecutor(a.jobs) as pool:
    rows = list(pool.map(lambda j: one(*j), jobs))
bad = [r for r in rows if not r["ok"]]
for r in rows:
    print(("ok  " if r["ok"] else "BAD ") + f"{r['task']:14} {r['cand']:16} want={r['want']:6} got={r['got']:6} tests={r.get('tests_pass', '-')} {'; '.join(r['why'])}")
    if not r["ok"]:
        print("     ", r.get("oracle_out", "")[-400:].replace("\n", "\n      "), r.get("tests_out", "")[-400:].replace("\n", "\n      "))
RESULTS.mkdir(exist_ok=True)
if not a.tasks:
    with open(a.out, "w", encoding="utf-8") as f:
        json.dump(rows, f, ensure_ascii=False, indent=1)
print(f"{len(rows) - len(bad)}/{len(rows)} ok")
sys.exit(1 if bad else 0)
