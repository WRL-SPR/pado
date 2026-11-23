"""How much the Claude reviewer's model matters (PROTOCOL §5): Codex's natural results on six
tasks, reviewed again by Claude Code with its default model, beside the haiku review they got.
The planted results of the same six tasks go through run_seeded.py twice (--review claude with
and without --review-model haiku) for the same comparison.

  python bench/review_compare.py [--model M] [--out FILE]
"""
import argparse
import json

from common import RESULTS, RUNS, cross_review, review_holds, review_prompt, sh
from tasks import TASKS

SIX = ["t01-slugify", "t02-median", "t04-roman", "b03-duration", "d02-report", "e01-clean"]
ap = argparse.ArgumentParser()
ap.add_argument("--model", help="the Claude model to compare with haiku; default: Claude Code's own")
ap.add_argument("--src", default=str(RESULTS / "agents-codex-gpt-6-luna.jsonl"))
ap.add_argument("--out", default=str(RESULTS / "review-compare-agents.json"))
a = ap.parse_args()

rows = []
for line in open(a.src, encoding="utf-8"):
    r = json.loads(line)
    if r.get("run_failed") or r["task"] not in SIX or not r.get("review") or r["rep"] != 0:
        continue
    task = TASKS[r["task"]]
    path = RUNS / "agents" / r["agent"] / f"{r['task']}-r{r['rep']}"
    base = sh(["git", "rev-list", "--max-parents=0", "HEAD"], cwd=path)[1].strip()  # the task's base commit
    again = cross_review(path, review_prompt(task, path, base, r["changed"]), "claude", a.model)
    row = {"task": r["task"], "label": r["label"], "haiku_holds": review_holds(r["review"]), "other_holds": review_holds(again), "haiku": r["review"].get("answer"), "other": again}
    rows.append(row)
    print(json.dumps({k: row[k] for k in ("task", "label", "haiku_holds", "other_holds")}, ensure_ascii=False), flush=True)
with open(a.out, "w", encoding="utf-8") as f:
    json.dump({"meta": {"model": a.model or "claude-code-default"}, "rows": rows}, f, ensure_ascii=False, indent=1)
print("saved", a.out)
