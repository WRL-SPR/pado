"""Offline ONNX inference. Imports no torch/transformers and never executes a task."""
import argparse
import json
import time
from pathlib import Path

from router import ARTIFACTS, HERE, corpus, decide


class LocalRouter:
    def __init__(self, path, precision="int8"):
        import onnxruntime as ort
        from tokenizers import Tokenizer
        self.manifest = json.loads((path / "manifest.json").read_text(encoding="utf-8"))
        self.tokenizer = Tokenizer.from_file(str(path / "tokenizer.json"))
        # Serialized tokenizers can carry truncation from their upstream config.
        self.tokenizer.no_truncation()
        options = ort.SessionOptions()
        options.intra_op_num_threads = 4
        filename = "model.int8.onnx" if precision == "int8" else "model.onnx"
        self.session = ort.InferenceSession(str(path / filename), options,
                                            providers=["CPUExecutionProvider"])

    def predict(self, text, candidates):
        import numpy as np
        if not text.strip() or len(text) > 4096:
            return {"decision": {"status": "needs_review", "reason": "invalid_input"}}
        tokens = self.tokenizer.encode(text)
        if len(tokens.ids) > self.manifest["max_tokens"]:
            return {"decision": {"status": "needs_review", "reason": "input_too_long"}}
        inputs = {"input_ids": np.array([tokens.ids], dtype=np.int64),
                  "attention_mask": np.array([tokens.attention_mask], dtype=np.int64),
                  "token_type_ids": np.array([tokens.type_ids], dtype=np.int64)}
        logits = self.session.run(None, inputs)[0][0]
        if not np.isfinite(logits).all():
            return {"decision": {"status": "needs_review", "reason": "invalid_logits"}}
        probs = np.exp(logits - logits.max())
        probs /= probs.sum()
        label = self.manifest["labels"][int(probs.argmax())]
        probability = float(probs.max())
        return {"intent": label, "probability": probability,
                "decision": decide(label, probability, candidates, self.manifest["threshold"])}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--path", type=Path, default=ARTIFACTS / "onnx")
    parser.add_argument("--text")
    parser.add_argument("--candidates", type=Path)
    parser.add_argument("--benchmark", action="store_true")
    parser.add_argument("--precision", choices=["int8", "fp32"], default="int8")
    args = parser.parse_args()
    router = LocalRouter(args.path, args.precision)
    if args.benchmark:
        import psutil
        rows = corpus()[1]
        router.predict(rows[0][0], [])  # warmup, not measured
        details, timings = [], []
        for text, target in rows:
            start = time.perf_counter()
            prediction = router.predict(text, [])
            timings.append((time.perf_counter() - start) * 1000)
            details.append({"text": text, "expected": router.manifest["labels"][target], **prediction})
        accepted = [d for d in details if d["probability"] >= .8 and d["intent"] not in {"clarify", "parallel", "recover"}]
        timings.sort()
        result = {"accuracy": sum(d["intent"] == d["expected"] for d in details)/len(details),
                  "accepted": len(accepted), "accepted_errors": sum(d["intent"] != d["expected"] for d in accepted),
                  "end_to_end_p50_ms": timings[len(timings)//2],
                  "end_to_end_p95_ms": timings[int(len(timings)*.95)],
                  "process_rss_mb": psutil.Process().memory_info().rss / 2**20,
                  "model_bytes": (args.path / ("model.int8.onnx" if args.precision == "int8" else "model.onnx")).stat().st_size,
                  "precision": args.precision,
                  "details": details}
        filename = "result-onnx.json" if args.precision == "int8" else "result-onnx-fp32.json"
        (HERE / filename).write_text(json.dumps(result, ensure_ascii=False, indent=2), encoding="utf-8")
        assert router.predict("", [])["decision"]["status"] == "needs_review"
        assert router.predict("가"*4097, [])["decision"]["status"] == "needs_review"
        assert router.predict("단어 "*1000, [])["decision"]["reason"] == "input_too_long"
        assert router.predict("누락된 입력 검사를 넣어줘", [])["decision"]["status"] == "needs_review"
        assert "torch" not in __import__("sys").modules
        print(json.dumps({k: v for k, v in result.items() if k != "details"}))
    else:
        if not args.text:
            parser.error("--text or --benchmark required")
        candidates = json.loads(args.candidates.read_text(encoding="utf-8")) if args.candidates else []
        print(json.dumps(router.predict(args.text, candidates), ensure_ascii=False))


if __name__ == "__main__":
    main()
