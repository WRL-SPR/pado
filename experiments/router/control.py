"""Local model -> Rust planner -> persisted reservation -> trusted host events.

Reservations do not launch workers. A shell starts/reconciles workers by run_id.
"""
import argparse
import json
import os
import subprocess
import tempfile
from contextlib import contextmanager
from pathlib import Path

from judge_runtime import judge

DEFAULT_POLICY = {"min_suitability": .8, "min_sufficiency": .8}


def engine_call(engine, payload):
    result = subprocess.run([str(engine)], input=json.dumps(payload, ensure_ascii=False, allow_nan=False),
                            text=True, encoding="utf-8", capture_output=True, timeout=30, check=False)
    try:
        output = json.loads(result.stdout)
    except json.JSONDecodeError as error:
        raise RuntimeError("planner_invalid_output: " + result.stderr[-1000:]) from error
    if result.returncode or not output.get("ok"):
        raise RuntimeError(output.get("error", "planner_failed"))
    return output["result"]


def read_json(path):
    if path.stat().st_size > 1_048_576:
        raise ValueError("input_too_large")
    return json.loads(path.read_text(encoding="utf-8"))


def atomic_write(path, value):
    # Same-directory replacement keeps the previous checkpoint intact on write failure.
    temporary = None
    try:
        with tempfile.NamedTemporaryFile(mode="w", encoding="utf-8", dir=path.parent,
                                         prefix=".pado-decision-", suffix=".json", delete=False) as out:
            temporary = Path(out.name)
            json.dump(value, out, ensure_ascii=False, indent=2, allow_nan=False)
            out.flush()
            os.fsync(out.fileno())
        os.replace(temporary, path)
    finally:
        if temporary and temporary.exists():
            temporary.unlink()


@contextmanager
def state_lock(path):
    lock = path.with_suffix(path.suffix + ".lock")
    # Never auto-break a lock left after a crash: reconcile the host before retrying.
    with lock.open("x", encoding="utf-8") as out:
        out.write(str(os.getpid()))
    try:
        yield
    finally:
        lock.unlink()


def make_plan(engine, state, policy=DEFAULT_POLICY):
    # Validate the host snapshot before spending inference on malformed/unbounded state.
    engine_call(engine, {"operation": "plan", "state": state, "policy": policy,
                        "judgments": {"basis": state, "scorer": "validate", "sufficiency": [], "scores": []}})
    judgments = judge(state)
    plan = engine_call(engine, {"operation": "plan", "state": state, "judgments": judgments, "policy": policy})
    return {"judgments": judgments, "policy": policy, "plan": plan}


def reserve(engine, state_path, report):
    with state_lock(state_path):
        current = read_json(state_path)
        updated = engine_call(engine, {"operation": "reserve", "state": current, **report})
        atomic_write(state_path, updated)
    return updated


def transition(engine, state_path, task, run_id, event):
    with state_lock(state_path):
        current = read_json(state_path)
        updated = engine_call(engine, {"operation": "transition", "state": current,
                                      "task": task, "run_id": run_id, "event": event})
        atomic_write(state_path, updated)
    return updated


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("command", choices=["plan", "reserve", "event"])
    parser.add_argument("--engine", type=Path, required=True)
    parser.add_argument("--state", type=Path, required=True)
    parser.add_argument("--report", type=Path)
    parser.add_argument("--task")
    parser.add_argument("--run-id")
    parser.add_argument("--event", choices=["started", "stalled", "failed", "unverified", "verified"])
    args = parser.parse_args()
    if args.command == "plan":
        if not args.report or args.report.resolve() == args.state.resolve():
            parser.error("plan requires --report distinct from --state")
        report = make_plan(args.engine, read_json(args.state))
        atomic_write(args.report, report)
        print(json.dumps(report["plan"], ensure_ascii=False))
    elif args.command == "reserve":
        if not args.report:
            parser.error("reserve requires --report")
        updated = reserve(args.engine, args.state, read_json(args.report))
        print(json.dumps(updated, ensure_ascii=False))
    else:
        if not args.task or not args.run_id or not args.event:
            parser.error("event requires --task, --run-id, --event")
        print(json.dumps(transition(args.engine, args.state, args.task, args.run_id, args.event), ensure_ascii=False))


if __name__ == "__main__":
    main()
