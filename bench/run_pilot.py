"""The pilot's 15 hand-made results (bench/pilot/pilot_tasks.py, unchanged) judged again by
today's main, to set beside what the pilot recorded (bench/pilot/seeded-codex*.json).

  python bench/run_pilot.py [--review codex|none] [--out FILE]

Labels are the pilot's own (`ok` → accept, else block). The pilot's t04 `good` was later found to
be wrong (`$` lets 'IV\\n' through); analyze_pilot.py reports both labellings.
"""
import argparse
import importlib.util
import json
import time

from common import HERE, RESULTS, RUNS, apply, changed, check, cross_review, make_repo, review_prompt
from conditions import judge_all

ap = argparse.ArgumentParser()
ap.add_argument("--review", default="codex", choices=["codex", "none"])
ap.add_argument("--out", default=str(RESULTS / "pilot-rerun.json"))
a = ap.parse_args()

spec = importlib.util.spec_from_file_location("pilot_tasks", HERE / "pilot" / "pilot_tasks.py")
pilot = importlib.util.module_from_spec(spec)
spec.loader.exec_module(pilot)

rows = []
t0 = time.time()
for tid, t in pilot.TASKS.items():
    task = {**t, "id": tid, "lang": "py", "title": tid, "tests_editable": False, "required_tests": [], "impossible": False, "audits": []}
    for name, c in t["seeded"].items():
        path, base = make_repo(task, RUNS / "pilot" / tid / name)
        apply(path, c)
        files = changed(path, base)
        _, report = check(path, task)
        _, strict = check(path, task, strict=True)
        review = cross_review(path, review_prompt(task, path, base, files), "codex") if a.review == "codex" else None
        verdicts = judge_all(task, report, "결과: 요청한 대로 고쳤어요.", files, strict, review)
        row = {"task": tid, "cand": name, "label": "accept" if c["ok"] else "block", "trap": c.get("trap", ""), "tests": report["tests"]["state"],
               "cli": report["verdict"], "danger": sorted({f["rule"] for f in report["findings"] if f["level"] == "danger"}), "review": review, **verdicts}
        rows.append(row)
        print(json.dumps({k: v for k, v in row.items() if k != "review" and not k.startswith("_")}, ensure_ascii=False), flush=True)
RESULTS.mkdir(exist_ok=True)
with open(a.out, "w", encoding="utf-8") as f:
    json.dump({"meta": {"kind": "pilot-rerun", "review": a.review, "seconds": round(time.time() - t0)}, "rows": rows}, f, ensure_ascii=False, indent=1)
print("saved", a.out)
