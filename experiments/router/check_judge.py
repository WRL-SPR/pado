"""Development evaluation, export equivalence, and opaque-ID invariance checks."""
import copy
import json
import sys
import time

from judge_runtime import Judge
from router import HERE


def main():
    # Import training-only metadata without loading torch.
    from judgments import PROFILES
    data = json.loads((HERE / "data.json").read_text(encoding="utf-8"))
    expected = json.loads((HERE / "result-judgments.json").read_text(encoding="utf-8"))
    results = {}
    for precision in ["fp32", "int8"]:
        judge = Judge(precision)
        candidates = [{"id": k, "description": text, "capabilities": [k]} for k, text in PROFILES.items()]
        details, times = [], []
        for kind, group in data.items():
            for text in group["test"]:
                state = {"context": "", "tasks": [{"id": "task", "request": text, "context": "", "status": "pending"}],
                         "candidates": candidates}
                started = time.perf_counter()
                output = judge.judge(state)
                times.append((time.perf_counter()-started)*1000)
                scores = {v["candidate"]: v["suitability"] for v in output["scores"]}
                sufficient = output["sufficiency"][0]["sufficient"]
                prediction = max(scores, key=scores.get)
                details.append({"request": text, "expected": kind, "predicted": prediction,
                                "sufficiency": sufficient, "scores": scores})
        if precision == "fp32":
            assert [d["predicted"] for d in details] == [d["predicted"] for d in expected["details"]]
            assert max(abs(a["sufficiency"]-b["sufficiency"]) for a,b in zip(details, expected["details"])) < 1e-4
        known = [d for d in details if d["expected"] != "clarify"]
        accepted = [d for d in details if d["sufficiency"] >= .8 and max(d["scores"].values()) >= .8]
        times.sort()
        results[precision] = {"top1": sum(d["predicted"]==d["expected"] for d in known)/len(known),
                              "rankable_requests": len(known), "accepted": len(accepted),
                              "accepted_errors": sum(d["predicted"] != d["expected"] for d in accepted),
                              "seven_candidates_p50_ms": times[len(times)//2], "details": details}
        original = judge.judge(state)
        renamed = copy.deepcopy(state)
        mapping = {c["id"]: f"opaque-{n}" for n,c in enumerate(renamed["candidates"])}
        for c in renamed["candidates"]:
            c["id"] = mapping[c["id"]]
        renamed["candidates"].reverse()
        reordered = judge.judge(renamed)
        scores = {s["candidate"]: s["suitability"] for s in reordered["scores"]}
        assert all(abs(scores[mapping[s["candidate"]]]-s["suitability"]) < 1e-6 for s in original["scores"])
        assert judge.judge({"context": "", "tasks": [{"id": "long", "request": "단어 "*1000,
            "context": "", "status": "pending"}], "candidates": candidates})["sufficiency"] == []
    assert "torch" not in sys.modules
    (HERE / "result-judge-runtime.json").write_text(json.dumps(results, ensure_ascii=False, indent=2), encoding="utf-8")
    print(json.dumps({k:{name:value for name,value in v.items() if name != "details"} for k,v in results.items()}))


if __name__ == "__main__":
    main()
