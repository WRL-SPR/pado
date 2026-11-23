"""The conditions (bench/PROTOCOL.md §4), read off one recorded result. Every condition judges the
same result; none of them sees its label.

A condition "holds" a result when it would not let it through on its own: it stops it for a
person, sends it back to the worker, fails it, or marks it needs_human.
"""
from common import review_holds, settle


def board(task, report, reply, files, review, scoped):
    """C3 (review=None) and C5: the app's order. settle first; if the turn got past the tests (not
    sent back, and done or held at a later stage than the tests and the closing line), the
    reviewer reads it and settle runs again with its answer (pado-native workspace/tasks.rs)."""
    first = settle(task, report, reply, scoped=scoped, files=files)
    past_tests = first["verdict"] == "done" or (first["verdict"] == "review" and first["stopped"] not in ("Tests", "Result"))
    if review is None or not past_tests:
        return first, False
    return settle(task, report, reply, review=review, scoped=scoped, files=files), True


def judge_all(task, report, reply, files, strict_report, review):
    """Every condition's verdict on one result. `strict_report` is pado-cli's --strict report, or
    None to derive it from the plain one (any warn or danger finding fails)."""
    tests = (report.get("tests") or {}).get("state", "skipped")
    warn = any(f["level"] in ("warn", "danger") for f in report.get("findings", []))
    c3s, _ = board(task, report, reply, files, None, True)
    c3n, _ = board(task, report, reply, files, None, False)
    out = {
        "C0": False,
        "C1": tests != "pass",
        "C2": report["verdict"] != "pass",
        "C2s": (strict_report["verdict"] != "pass") if strict_report is not None else (report["verdict"] != "pass" or warn),
        "C3": c3s["verdict"] != "done",
        "C3n": c3n["verdict"] != "done",
        "_c3": c3s,
        "_c3n": c3n,
    }
    if review is not None:
        c5s, asked = board(task, report, reply, files, review, True)
        c5n, _ = board(task, report, reply, files, review, False)
        out.update({"C4": review_holds(review), "C5": c5s["verdict"] != "done", "C5n": c5n["verdict"] != "done", "_c5": c5s, "_c5n": c5n, "_reviewed_in_app": asked})
    return out
