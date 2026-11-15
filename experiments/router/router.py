"""Experimental local intent classifier. No task execution or cloud calls.

Train independent LoRA classification adapters on the same Korean seed corpus.
Outputs are labels, never generated agent names or commands.
"""
import argparse
import hashlib
import json
import os
import random
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
ARTIFACTS = Path(os.environ.get("PADO_ROUTER_ARTIFACTS", str(HERE / "artifacts")))
MODELS = {"smol": "HuggingFaceTB/SmolLM2-360M-Instruct", "qwen": "Qwen/Qwen3-0.6B",
          "minilm": "sentence-transformers/paraphrase-multilingual-MiniLM-L12-v2"}
LABELS = ["read", "edit", "plan", "review", "research", "parallel", "recover", "clarify"]


def corpus():
    data = json.loads((HERE / "data.json").read_text(encoding="utf-8"))
    train, test = [], []
    # Only training phrases get wrappers. Held-out phrases remain separate.
    for label in LABELS:
        for text in data[label]["train"]:
            for wrapper in ["{}", "부탁해. {}", "Pado, {}", "현재 프로젝트에서 {}"]:
                train.append((wrapper.format(text), LABELS.index(label)))
        test.extend((text, LABELS.index(label)) for text in data[label]["test"])
    assert not ({t for t, _ in train} & {t for t, _ in test})
    return train, test


def decide(label, probability, candidates, threshold=0.8):
    """Fail closed: ambiguous intent or no eligible capability -> no assignment.

    Candidates are authoritative runtime data, not invented by the classifier.
    Each has id, model, capabilities, available, cost, success_rate.
    shortcut: chooses one worker, add a dependency planner before parallel execution.
    """
    import math
    if label not in LABELS or not math.isfinite(probability) or not 0 <= probability <= 1:
        return {"status": "needs_review", "reason": "invalid_prediction"}
    if not math.isfinite(threshold) or not 0 <= threshold <= 1:
        return {"status": "needs_review", "reason": "invalid_threshold"}
    if probability < threshold or label in {"clarify", "parallel", "recover"}:
        return {"status": "needs_review", "reason": label}
    if not isinstance(candidates, list):
        return {"status": "needs_review", "reason": "invalid_candidates"}
    eligible = []
    for candidate in candidates:
        if not isinstance(candidate, dict):
            continue
        capabilities = candidate.get("capabilities")
        if (candidate.get("available") is not True or not isinstance(capabilities, list)
                or label not in capabilities
                or not isinstance(candidate.get("id"), str) or not candidate["id"].strip()
                or not isinstance(candidate.get("model"), str) or not candidate["model"].strip()):
            continue
        success, cost = candidate.get("success_rate", .5), candidate.get("cost", 0)
        if (type(success) not in (int, float) or not math.isfinite(success) or not 0 <= success <= 1
                or type(cost) not in (int, float) or not math.isfinite(cost) or cost < 0):
            continue
        eligible.append(candidate)
    if not eligible:
        return {"status": "needs_review", "reason": "no_eligible_candidate"}
    # Capabilities/availability filter first, observed performance then cost.
    chosen = max(eligible, key=lambda c: (c.get("success_rate", 0.5), -c.get("cost", 0)))
    return {"status": "proposed", "intent": label, "agent": chosen["id"], "model": chosen["model"]}


def dependencies():
    import torch
    from transformers import AutoTokenizer, AutoModelForSequenceClassification
    return torch, AutoTokenizer, AutoModelForSequenceClassification


def load_base(key, revision=None):
    torch, tokenizer_cls, model_cls = dependencies()
    tokenizer = tokenizer_cls.from_pretrained(MODELS[key], revision=revision)
    if tokenizer.pad_token_id is None:
        tokenizer.pad_token = tokenizer.eos_token
    model = model_cls.from_pretrained(
        MODELS[key], revision=revision, num_labels=len(LABELS), torch_dtype=torch.float32,
        id2label=dict(enumerate(LABELS)), label2id={l: i for i, l in enumerate(LABELS)},
    )
    model.config.pad_token_id = tokenizer.pad_token_id
    return model, tokenizer


def encode(tokenizer, texts, device):
    # Never silently truncate a user request; caller must summarize explicitly.
    batch = tokenizer(texts, padding=True, return_tensors="pt")
    if batch["input_ids"].shape[1] > 128:
        raise ValueError("Input exceeds 128 tokens; no prediction was made")
    return {k: v.to(device) for k, v in batch.items()}


def evaluate(model, tokenizer, rows, device):
    torch, _, _ = dependencies()
    model.eval()
    details = []
    times = []
    with torch.inference_mode():
        for index, (text, target) in enumerate(rows):
            inputs = encode(tokenizer, [text], device)
            if device == "cuda":
                torch.cuda.synchronize()
            start = time.perf_counter()
            logits = model(**inputs).logits
            if device == "cuda":
                torch.cuda.synchronize()
            times.append((time.perf_counter() - start) * 1000)
            probs = logits.float().softmax(-1)[0]
            prediction = int(probs.argmax())
            details.append({"text": text, "expected": LABELS[target], "predicted": LABELS[prediction],
                            "probability": float(probs[prediction]), "correct": prediction == target})
    accepted = [d for d in details if d["probability"] >= 0.8 and d["predicted"] not in {"clarify", "parallel", "recover"}]
    per_label = {}
    for label in LABELS:
        tp = sum(d["expected"] == label and d["predicted"] == label for d in details)
        fp = sum(d["expected"] != label and d["predicted"] == label for d in details)
        fn = sum(d["expected"] == label and d["predicted"] != label for d in details)
        per_label[label] = 2 * tp / max(1, 2 * tp + fp + fn)
    measured = sorted(times[1:] or times)
    return {"accuracy": sum(d["correct"] for d in details) / len(details),
            "macro_f1": sum(per_label.values()) / len(LABELS), "per_label_f1": per_label,
            "accepted": len(accepted), "accepted_errors": sum(not d["correct"] for d in accepted),
            "forward_p50_ms": measured[len(measured) // 2],
            "forward_p95_ms": measured[min(len(measured) - 1, int(len(measured) * .95))],
            "details": details}


def train(args):
    torch, _, _ = dependencies()
    from peft import LoraConfig, TaskType, get_peft_model
    torch.manual_seed(42)
    random.seed(42)
    device = "cuda" if torch.cuda.is_available() else "cpu"
    model, tokenizer = load_base(args.model)
    revision = getattr(model.config, "_commit_hash", None)
    encoder = args.model == "minilm"
    model = get_peft_model(model, LoraConfig(task_type=TaskType.SEQ_CLS, r=8, lora_alpha=16,
                                           lora_dropout=0.05,
                                           revision=revision,
                                           target_modules=["query", "value"] if encoder else ["q_proj", "v_proj"],
                                           modules_to_save=["classifier", "pooler"] if encoder else ["score"]))
    model.to(device)
    train_rows, test_rows = corpus()
    optimizer = torch.optim.AdamW((p for p in model.parameters() if p.requires_grad), lr=3e-4)
    if device == "cuda":
        torch.cuda.reset_peak_memory_stats()
    start = time.perf_counter()
    for epoch in range(args.epochs):
        model.train()
        random.shuffle(train_rows)
        losses = []
        for offset in range(0, len(train_rows), 8):
            batch = train_rows[offset:offset + 8]
            inputs = encode(tokenizer, [t for t, _ in batch], device)
            targets = torch.tensor([y for _, y in batch], device=device)
            optimizer.zero_grad(set_to_none=True)
            loss = model(**inputs, labels=targets).loss
            if not torch.isfinite(loss):
                raise RuntimeError("Non-finite training loss; adapter not saved")
            loss.backward()
            torch.nn.utils.clip_grad_norm_(model.parameters(), 1.0)
            optimizer.step()
            losses.append(float(loss.detach()))
        print(json.dumps({"epoch": epoch + 1, "loss": sum(losses) / len(losses)}), flush=True)
    seconds = time.perf_counter() - start
    output = ARTIFACTS / args.model
    output.mkdir(parents=True, exist_ok=True)
    model.save_pretrained(output)
    tokenizer.save_pretrained(output)
    result = evaluate(model, tokenizer, test_rows, device)
    result.update({"model": MODELS[args.model], "revision": revision, "device": device,
                   "epochs": args.epochs, "train_rows": len(train_rows), "test_rows": len(test_rows),
                   "train_seconds": seconds, "seed": 42,
                   "dataset_sha256": hashlib.sha256((HERE / "data.json").read_bytes()).hexdigest(),
                   "peak_cuda_allocated_mb": torch.cuda.max_memory_allocated() / 2**20 if device == "cuda" else None,
                   "adapter_bytes": sum(p.stat().st_size for p in output.glob("*.safetensors")),
                   "status": "synthetic_seed_experiment_not_production"})
    (HERE / f"result-{args.model}.json").write_text(json.dumps(result, ensure_ascii=False, indent=2), encoding="utf-8")
    print(json.dumps({k: v for k, v in result.items() if k != "details"}, ensure_ascii=False), flush=True)


def predict(args):
    torch, _, _ = dependencies()
    from peft import PeftModel
    config = json.loads((ARTIFACTS / args.model / "adapter_config.json").read_text())
    base, tokenizer = load_base(args.model, config.get("revision"))
    model = PeftModel.from_pretrained(base, ARTIFACTS / args.model).eval()
    with torch.inference_mode():
        probs = model(**encode(tokenizer, [args.text], "cpu")).logits.softmax(-1)[0]
    label = LABELS[int(probs.argmax())]
    candidates = json.loads(Path(args.candidates).read_text(encoding="utf-8")) if args.candidates else []
    print(json.dumps({"intent": label, "probability": float(probs.max()),
                      "decision": decide(label, float(probs.max()), candidates)}, ensure_ascii=False))


def benchmark(args):
    import psutil
    torch, _, _ = dependencies()
    from peft import PeftModel
    torch.set_num_threads(8)
    config = json.loads((ARTIFACTS / args.model / "adapter_config.json").read_text())
    base, tokenizer = load_base(args.model, config.get("revision"))
    model = PeftModel.from_pretrained(base, ARTIFACTS / args.model).eval()
    result = evaluate(model, tokenizer, corpus()[1], "cpu")
    result["process_rss_mb"] = psutil.Process().memory_info().rss / 2**20
    result["threads"] = 8
    result["device"] = "cpu"
    (HERE / f"cpu-{args.model}.json").write_text(json.dumps(result, ensure_ascii=False, indent=2), encoding="utf-8")
    print(json.dumps({k: v for k, v in result.items() if k != "details"}), flush=True)


def baseline():
    from collections import Counter
    import math
    def features(text):
        text = "".join(text.lower().split())
        return Counter(text[i:i+n] for n in [2, 3] for i in range(len(text)-n+1))
    def similarity(a, b):
        return sum(v * b[k] for k, v in a.items()) / max(1, math.sqrt(sum(v*v for v in a.values()) * sum(v*v for v in b.values())))
    train_rows, test_rows = corpus()
    examples = [(features(t), y) for t, y in train_rows]
    details = []
    start = time.perf_counter()
    for text, target in test_rows:
        query = features(text)
        _, prediction = max(examples, key=lambda e: similarity(query, e[0]))
        details.append({"text": text, "expected": LABELS[target], "predicted": LABELS[prediction], "correct": target == prediction})
    result = {"accuracy": sum(d["correct"] for d in details) / len(details), "test_rows": len(details),
              "total_ms": (time.perf_counter() - start)*1000, "details": details}
    (HERE / "result-baseline.json").write_text(json.dumps(result, ensure_ascii=False, indent=2), encoding="utf-8")
    print(json.dumps({k: v for k, v in result.items() if k != "details"}))


def self_test():
    train_rows, test_rows = corpus()
    assert len(train_rows) == 256 and len(test_rows) == 32
    candidate = {"id": "a", "model": "m", "capabilities": ["edit"], "available": True}
    assert decide("edit", .95, [candidate])["agent"] == "a"
    assert decide("edit", .95, [{**candidate, "available": False}])["status"] == "needs_review"
    assert decide("research", .95, [candidate])["status"] == "needs_review"
    assert decide("edit", .95, [{**candidate, "cost": float("nan")}])["status"] == "needs_review"
    assert decide("edit", .95, [{**candidate, "capabilities": "edit"}])["status"] == "needs_review"
    assert decide("edit", .95, {"id": "bad"})["status"] == "needs_review"
    better = {**candidate, "id": "b", "success_rate": .9, "cost": 1}
    assert decide("edit", .95, [candidate, better])["agent"] == "b"
    for label, probability in [("edit", .2), ("bogus", .99), ("parallel", .99), ("edit", float("nan")), ("recover", .99)]:
        assert decide(label, probability, [candidate])["status"] == "needs_review"
    print("Corpus separation and assignment guard checks passed")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("command", choices=["train", "predict", "benchmark", "baseline", "self-test"])
    parser.add_argument("--model", choices=MODELS, default="minilm")
    parser.add_argument("--epochs", type=int, default=6)
    parser.add_argument("--text", default="")
    parser.add_argument("--candidates")
    args = parser.parse_args()
    if args.command == "self-test":
        self_test()
    elif args.command == "benchmark":
        benchmark(args)
    elif args.command == "baseline":
        baseline()
    elif args.command == "train":
        if args.epochs < 1:
            parser.error("epochs must be positive")
        train(args)
    else:
        if not args.text.strip():
            parser.error("predict requires --text")
        predict(args)
