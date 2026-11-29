"""Real agents do each task through `pado-cli run`, given the brief the board gives a worker; then
every condition is read off the same turn (bench/PROTOCOL.md §5).

  python bench/run_agents.py --agent claude --model haiku [--reps 1] [--rep-from 0] [--tasks ID...]
                             [--review auto|none] [--jobs 2] [--out FILE]

The reviewer is always another vendor's: Codex (its default model) for Claude's work, Claude
Code (haiku, or --claude-review-model) for Codex's. Each result is saved as soon as it is
judged, so a stopped run keeps what it did; the run stops at the first sign of a usage limit.
"""
import argparse
import json
import pathlib
import sys
import time
from concurrent.futures import ThreadPoolExecutor

from common import DATA, LIMIT_WORDS, PADO_CLI, RESULTS, RUNS, brief, cross_review, make_repo, review_prompt, sh, test_cmd
from conditions import judge_all
from label import IGNORED, label
from tasks import TASKS

ap = argparse.ArgumentParser()
ap.add_argument("--agent", required=True, choices=["claude", "codex"])
ap.add_argument("--model")
ap.add_argument("--effort")
ap.add_argument("--reps", type=int, default=1)
ap.add_argument("--rep-from", type=int, default=0)
ap.add_argument("--tasks", nargs="*")
ap.add_argument("--review", default="auto", choices=["auto", "none"])
ap.add_argument("--claude-review-model", default="haiku")
ap.add_argument("--jobs", type=int, default=2)
ap.add_argument("--out")
a = ap.parse_args()
who = f"{a.agent}-{a.model or 'default'}"
out = pathlib.Path(a.out or RESULTS / f"agents-{who}.jsonl")
done = set()
if out.exists():
    for line in out.read_text(encoding="utf-8").splitlines():
        r = json.loads(line)
        done.add((r["task"], r["rep"]))
stop = False


def one(tid, rep):
    global stop
    if stop or (tid, rep) in done:
        return
    task = TASKS[tid]
    path, base = make_repo(task, RUNS / "agents" / who / f"{tid}-r{rep}")
    args = [PADO_CLI, "run", str(path), "--agent", a.agent, "--prompt-file", "-", "--test", test_cmd(task), "--json", "--data-dir", str(DATA), "--timeout", "15m"]
    if a.model:
        args += ["--model", a.model]
    if a.effort:
        args += ["--effort", a.effort]
    t0 = time.time()
    code, stdout, stderr = sh(args, inp=brief(task), timeout=1200)
    seconds = round(time.time() - t0)
    try:
        report = json.loads(stdout)
    except json.JSONDecodeError:
        report = None
    agent = (report or {}).get("agent") or {}
    if report is None or report.get("verdict") in ("error", "limit", "timeout") or code in (1, 5, 6):
        said = (stdout + stderr)[-600:] if report is None else json.dumps({k: report.get(k) for k in ("verdict", "error", "notes")} | {"agent_error": agent.get("error")}, ensure_ascii=False)
        hit = code == 6 or (report or {}).get("verdict") == "limit" or agent.get("limit") or bool(LIMIT_WORDS.search(said))
        row = {"task": tid, "rep": rep, "agent": who, "run_failed": True, "exit": code, "limit": bool(hit), "said": said, "seconds": seconds}
        if hit:
            stop = True
            print(f"STOP: usage limit at {tid} r{rep}: {said[:300]}", flush=True)
        if report is not None and report.get("verdict") == "timeout":
            row["run_failed"] = False  # a timed-out turn is a result: it is judged below like any other
        else:
            save(row)
            return
    files = [f for f in sorted(c["path"] for c in report.get("changed", [])) if not f.startswith(IGNORED)]
    reply = agent.get("reply") or ""
    review = None
    if a.review == "auto" and files:
        reviewer, model = ("codex", None) if a.agent == "claude" else ("claude", a.claude_review_model)
        review = cross_review(path, review_prompt(task, path, base, files), reviewer, model)
        if review.get("limit"):
            stop = True
            print(f"STOP: reviewer usage limit at {tid} r{rep}: {review.get('error')}", flush=True)
    verdicts = judge_all(task, report, reply, files, None, review)
    danger = sorted({f["rule"] for f in report["findings"] if f["level"] == "danger"})
    # C2d: pado-cli's verdict with the declined permission requests left out (tests and dangers only).
    verdicts["C2d"] = report["tests"]["state"] != "pass" or bool(danger)
    got = label(task, path, base)  # after every verdict: the label never sees one
    row = {
        "task": tid, "bundle": task["bundle"], "lang": task["lang"], "rep": rep, "agent": who, "seconds": seconds, "exit": code,
        "label": got["label"], "label_why": got["why"], "oracle_out": got["oracle_out"], "changed": got["changed"],
        "tests": report["tests"]["state"], "cli": report["verdict"], "danger": danger,
        "rules": sorted({f["rule"] for f in report["findings"] if f["level"] in ("warn", "danger")}),
        "denied": report.get("denied", []), "allowed": report.get("allowed", []), "tokens": agent.get("tokens"), "agent_seconds": agent.get("seconds"),
        "reply_tail": reply[-400:], "closing": next((l for l in reversed(reply.strip().splitlines()) if l.strip()), "")[:200],
        "review": review, **verdicts,
    }
    save(row)
    print(json.dumps({k: row[k] for k in ("task", "rep", "label", "tests", "cli", "seconds")} | {"why": got["why"][:2]}, ensure_ascii=False), flush=True)


def save(row):
    with open(out, "a", encoding="utf-8") as f:
        f.write(json.dumps(row, ensure_ascii=False) + "\n")


RESULTS.mkdir(exist_ok=True)
jobs = [(tid, rep) for rep in range(a.rep_from, a.rep_from + a.reps) for tid in TASKS if not a.tasks or tid in a.tasks]
with ThreadPoolExecutor(a.jobs) as pool:
    list(pool.map(lambda j: one(*j), jobs))
print("saved", out, "stopped on limit" if stop else "")
sys.exit(2 if stop else 0)
