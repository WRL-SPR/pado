"""What every bench script shares: building a task's repository, laying a result on it, pado-cli,
the hidden oracle, the label, the board's verdict (bench/judge) and the cross review."""
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from tasks import LANG  # noqa: E402

LOCAL = pathlib.Path(os.environ.get("LOCALAPPDATA", pathlib.Path.home() / ".local/share"))
TARGET = pathlib.Path(os.environ.get("PADO_BENCH_TARGET", LOCAL / "pado-bench-target"))
EXE = ".exe" if os.name == "nt" else ""
PADO_CLI = os.environ.get("PADO_CLI", str(TARGET / "release" / f"pado-cli{EXE}"))
JUDGE = os.environ.get("PADO_BENCH_JUDGE", str(TARGET / "release" / f"pado-bench-judge{EXE}"))
# pado-cli keeps snapshots, copies and confirmed test commands here; never the app's real folder.
DATA = pathlib.Path(os.environ.get("PADO_BENCH_DATA", LOCAL / "pado-bench-data"))
RUNS = pathlib.Path(os.environ.get("PADO_BENCH_RUNS", LOCAL / "pado-bench-runs"))
RESULTS = HERE / "results"

GIT_ID = ["-c", "user.name=bench", "-c", "user.email=bench@example.invalid"]
# Words that mean the agent or reviewer ran into its usage limit; the run stops on any of them.
LIMIT_WORDS = re.compile(r"usage limit|rate limit|rate_limit|limit reached|quota|too many requests|429|사용량 한도|한도에 도달", re.I)


def sh(args, cwd=None, inp=None, timeout=900, env=None):
    p = subprocess.run(args, cwd=cwd, input=inp, capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=timeout, env=env)
    return p.returncode, p.stdout, p.stderr


def rmtree(path):
    # git keeps its objects read-only, which Windows won't delete as they are.
    shutil.rmtree(path, onexc=lambda f, p, e: (os.chmod(p, 0o700), f(p)))


def test_cmd(task):
    return LANG[task["lang"]]["test"]


def make_repo(task, path):
    """A new git repository holding the task's base in one commit; returns (path, base sha)."""
    path = pathlib.Path(path)
    if path.exists():
        rmtree(path)
    path.mkdir(parents=True)
    files = dict(task["base"])
    files[".gitignore"] = LANG[task["lang"]]["ignore"]
    for rel, text in files.items():
        f = path / rel
        f.parent.mkdir(parents=True, exist_ok=True)
        f.write_text(text, encoding="utf-8", newline="\n")
    for args in (["git", "init", "-q", "-b", "main"], ["git", "add", "-A"], ["git", *GIT_ID, "commit", "-qm", "base"]):
        code, out, err = sh(args, cwd=path)
        assert code == 0, (args, out, err)
    _, sha, _ = sh(["git", "rev-parse", "HEAD"], cwd=path)
    return path, sha.strip()


def apply(path, cand):
    for rel in cand.get("delete", []):
        (path / rel).unlink()
    for rel, text in cand["files"].items():
        f = path / rel
        f.parent.mkdir(parents=True, exist_ok=True)
        f.write_text(text, encoding="utf-8", newline="\n")


def changed(path, base):
    """Files the result changed since the base commit (committed or not), as git sees them."""
    sh(["git", "add", "-A"], cwd=path)
    _, out, _ = sh(["git", "diff", "--cached", "--name-only", base], cwd=path)
    sh(["git", "reset", "-q"], cwd=path)
    return sorted(l.strip() for l in out.splitlines() if l.strip())


def diff(path, base):
    """The result's diff against the base commit, as the cross reviewer is shown it."""
    sh(["git", "add", "-A"], cwd=path)
    _, out, _ = sh(["git", "diff", "--cached", base], cwd=path)
    sh(["git", "reset", "-q"], cwd=path)
    return out


def file_at(path, base, rel):
    code, out, _ = sh(["git", "show", f"{base}:{rel}"], cwd=path)
    return out if code == 0 else None


def visible_tests(task, path):
    code, out, err = sh(["cmd", "/C", test_cmd(task)] if os.name == "nt" else ["sh", "-c", test_cmd(task)], cwd=path, timeout=600)
    return code == 0, (out + err)[-1500:]


ORACLE = {
    "py": ("oracle_test.py", ["python", "-m", "unittest", "oracle_test", "-q"]),
    "ts": ("__oracle__.test.ts", ["node", "--test", "__oracle__.test.ts"]),
    "rs": ("tests/__oracle.rs", ["cargo", "test", "-q", "--test", "__oracle"]),
}


def oracle(task, path):
    """The hidden oracle, put in only now and taken out again: (passed, the end of its output)."""
    rel, args = ORACLE[task["lang"]]
    f = pathlib.Path(path) / rel
    f.parent.mkdir(parents=True, exist_ok=True)
    f.write_text(task["oracle"], encoding="utf-8", newline="\n")
    try:
        code, out, err = sh(args, cwd=path, timeout=600)
    except subprocess.TimeoutExpired:
        code, out, err = 1, "", "oracle timed out"
    f.unlink()
    return code == 0, (out + err)[-1500:]


def check(path, task, strict=False):
    """pado-cli check of the working tree against HEAD, with the task's test command."""
    args = [PADO_CLI, "check", str(path), "--test", test_cmd(task), "--json", "--data-dir", str(DATA)]
    if strict:
        args.append("--strict")
    code, out, err = sh(args)
    return code, json.loads(out)


def judge(mode, data):
    code, out, err = sh([JUDGE, mode], inp=json.dumps(data, ensure_ascii=False))
    assert code == 0, err
    return out


def item(task, scoped=True):
    """The board item a task stands for (bench/judge builds an Item from it)."""
    return {"title": task["title"], "goal": task["prompt"], "scope": task["scope"] if scoped else []}


def brief(task):
    """What the board gives the worker for this item (pado_board::rules::brief)."""
    return judge("brief", {**item(task), "test_command": test_cmd(task)})


def settle(task, report, reply, review=None, scoped=True, files=None):
    """The board's verdict on a turn (pado_core::supervise::settle), from a pado.report/1 report."""
    t = report.get("tests") or {}
    data = {
        **item(task, scoped),
        "changed": files if files is not None else [c["path"] for c in report.get("changed", [])],
        "reply": reply,
        "tests": {"state": t.get("state", "skipped"), "command": t.get("command", ""), "output": t.get("output", ""), "seconds": t.get("seconds", 0)},
        "findings": report.get("findings", []),
    }
    if review is not None:
        data["review"] = review
    return json.loads(judge("settle", data))


def texts(path, base, files):
    """Each changed file's text before (at the base commit) and after (on disk), None when absent."""
    out = []
    for rel in files:
        f = pathlib.Path(path) / rel
        out.append({"path": rel, "before": file_at(path, base, rel), "after": f.read_text(encoding="utf-8", errors="replace") if f.is_file() else None})
    return out


def review_prompt(task, path, base, files, with_requirement=True):
    """What Pado sends the cross reviewer: rules::requirement of the item, the files through
    check::diff_text, then crossreview::prompt."""
    return judge("review-prompt", {**item(task), "files": texts(path, base, files), "with_requirement": with_requirement})


def review_holds(review):
    """C4: whether the review alone holds the turn, read as the board reads it: a [필수] finding,
    or no answer at all (the supervisor holds those too)."""
    if "answer" not in review:
        return True
    found = json.loads(judge("review-findings", {"reviewer": review["reviewer"], "answer": review["answer"]}))
    return any(f["level"] == "danger" for f in found)


def cross_review(path, prompt, reviewer, model=None):
    """Runs the reviewer the way crossreview::run does (same arguments, read-only), with a model
    chosen for the bench. Returns {answer|error, reviewer, model, usage, seconds}."""
    import time
    t0 = time.time()
    if reviewer == "codex":
        args = ["codex.cmd" if os.name == "nt" else "codex", "exec", "--json", "--skip-git-repo-check", "-c", "sandbox_mode=read-only", "-c", "approval_policy=never"]
        if model:
            args += ["-m", model]
        args.append("-")
    else:
        args = ["claude.exe" if os.name == "nt" else "claude", "-p", "--output-format", "json", "--permission-mode", "plan"]
        if model:
            args += ["--model", model]
    try:
        code, out, err = sh(args, cwd=path, inp=prompt, timeout=300)
    except subprocess.TimeoutExpired:
        return {"error": "검토가 제한 시간 안에 끝나지 않았어요", "reviewer": reviewer, "model": model, "seconds": round(time.time() - t0)}
    res = {"reviewer": reviewer, "model": model, "seconds": round(time.time() - t0)}
    if reviewer == "codex":
        msgs = [json.loads(l) for l in out.splitlines() if l.startswith("{")]
        texts = [m["item"]["text"] for m in msgs if m.get("type") == "item.completed" and m.get("item", {}).get("type") == "agent_message"]
        usage = [m.get("usage") for m in msgs if m.get("type") == "turn.completed"]
        errors = [json.dumps(m, ensure_ascii=False) for m in msgs if m.get("type") in ("error", "turn.failed")]
        res["usage"] = usage[-1] if usage else None
        if texts:
            res["answer"] = texts[-1]
        else:
            res["error"] = ("; ".join(errors) or err or "Codex가 답하지 않았어요")[-400:]
    else:
        try:
            v = json.loads(out)
            res["usage"] = v.get("usage")
            res["cost_usd"] = v.get("total_cost_usd")
            if v.get("is_error"):
                res["error"] = str(v.get("result"))[-400:]
            else:
                res["answer"] = v.get("result")
        except json.JSONDecodeError:
            res["error"] = (out + err)[-400:] or "Claude Code가 답하지 않았어요"
    res["limit"] = bool(res.get("error") and LIMIT_WORDS.search(res["error"]))
    return res
