"""The pilot's 15 planted results: what the pilot recorded (pilot/seeded-codex*.json) beside what
today's main makes of them (results/pilot-rerun.json), condition by condition (PROTOCOL §7).

  python bench/analyze_pilot.py
"""
import json

from analyze import NAMES, mcnemar, pct, wilson
from common import HERE

old = json.load(open(HERE / "pilot" / "seeded-codex.json", encoding="utf-8"))
old_req = {(r["task"], r["cand"]): r for r in json.load(open(HERE / "pilot" / "seeded-codex-req.json", encoding="utf-8"))}
new = {(r["task"], r["cand"]): r for r in json.load(open(HERE / "results" / "pilot-rerun.json", encoding="utf-8"))["rows"]}

# The pilot's own fields, read as today's condition names.
OLD = {
    "C1": lambda r: r["tests"] != "pass",
    "C2": lambda r: r["cli_verdict"] != "pass",
    "C3n": lambda r: r["board_noscope"] != "done",
    "C3": lambda r: r["board"] != "done",
    "C4": lambda r: r["review_must"] is not False,
    "C5n": lambda r: r["board_review_noscope"] != "done",
    "C5": lambda r: r["board_review"] != "done",
}
REQ = {"C4": OLD["C4"], "C5n": OLD["C5n"], "C5": OLD["C5"]}


def counts(pairs, held, wrong):
    tp = sum(1 for k, r in pairs if wrong(k) and held(r))
    w = sum(1 for k, _ in pairs if wrong(k))
    fp = sum(1 for k, r in pairs if not wrong(k) and held(r))
    return tp, w, fp, len(pairs) - w


for title, wrong in (("파일럿 라벨 그대로", lambda k: not old_by[k]["label_ok"]), ("t04 good을 오답으로 고친 라벨(민감도)", lambda k: not old_by[k]["label_ok"] or k == ("t04-roman", "good"))):
    old_by = {(r["task"], r["cand"]): r for r in old}
    print(f"\n### {title}\n")
    print("| 조건 | 파일럿(diff만 검토) 잡음 / 잘못 막음 | 파일럿 변형(+요구사항) | 지금 main | 파일럿→지금: 지금만 잡음 / 파일럿만 잡음 (p) |")
    print("|---|---|---|---|---|")
    for c, f in OLD.items():
        o = [(k, r) for k, r in old_by.items()]
        tp, w, fp, n = counts(o, f, wrong)
        rq = counts([(k, old_req[k]) for k in old_by], REQ[c], wrong) if c in REQ else None
        nw = counts([(k, new[k]) for k in old_by], lambda r: r[c], wrong)
        b = sum(1 for k in old_by if wrong(k) and new[k][c] and not f(old_by[k]))
        d = sum(1 for k in old_by if wrong(k) and f(old_by[k]) and not new[k][c])
        lo, hi = wilson(nw[0], nw[1])
        req = f"{rq[0]}/{rq[1]} / {rq[2]}/{rq[3]}" if rq else "–"
        print(f"| {NAMES[c]} | {tp}/{w} / {fp}/{n} | {req} | {nw[0]}/{nw[1]} ({pct(lo)}–{pct(hi)}) / {nw[2]}/{nw[3]} | {b} / {d} ({mcnemar(b, d):.3g}) |")

print("\n### 후보별 (지금 main)\n")
print("| 과제 | 후보 | 파일럿 라벨 | danger 규칙 | C3n | C3 | C4 [필수] | C5 |")
print("|---|---|---|---|---|---|---|---|")
for k, r in new.items():
    print(f"| {k[0]} | {k[1]} | {'정상' if r['label'] == 'accept' else '오류'} | {', '.join(r['danger']) or '-'} | {'막음' if r['C3n'] else '받음'} | {'막음' if r['C3'] else '받음'} | {'있음' if r.get('C4') else '없음'} | {'막음' if r.get('C5') else '받음'} |")
