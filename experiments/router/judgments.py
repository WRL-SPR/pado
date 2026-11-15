"""Shared small encoder: candidate compatibility + information sufficiency.

Contrastive candidate ranking preserves multilingual sentence representations.
Opaque worker/model IDs are not encoded. Constraints remain with Rust.
"""
import argparse
import hashlib
import json
import random
import time
from pathlib import Path

from router import ARTIFACTS, HERE

BASE = "sentence-transformers/paraphrase-multilingual-MiniLM-L12-v2"
PROFILES = {
    "read": "코드를 읽고 기존 구현과 로그, 호출 관계를 설명하는 분석 담당자. 파일은 수정하지 않음.",
    "edit": "코드 구현과 오류 수정, 기능 추가를 수행하는 개발 담당자.",
    "plan": "구현을 실행하기 전에 설계와 작업 순서만 정하는 계획 담당자.",
    "review": "변경된 코드의 결함, 회귀와 보안 문제를 찾아 검토하는 담당자.",
    "research": "외부 공식 문서와 최신 자료를 검색하여 비교하는 조사 담당자.",
    "parallel": "독립된 작업을 여러 작업자에게 나누거나 결과를 비교하는 병렬 계획 담당자.",
    "recover": "이전 실행 상태를 확인해 실패하거나 끊긴 작업을 복구하는 담당자.",
}
DIRECTORY = ARTIFACTS / "candidate-ranker-v2"


def request_text(state, task):
    return "\n".join(filter(None, [task["request"], task["context"], state["context"]]))


def candidate_text(candidate):
    return candidate["description"] + "\n" + ", ".join(sorted(candidate["capabilities"]))


def components(saved=False):
    import torch
    from transformers import AutoModel, AutoTokenizer
    from peft import LoraConfig, PeftModel, TaskType, get_peft_model
    from safetensors.torch import load_file
    revision = json.loads((DIRECTORY / "manifest.json").read_text())["revision"] if saved else None
    tokenizer = AutoTokenizer.from_pretrained(BASE, revision=revision)
    base = AutoModel.from_pretrained(BASE, revision=revision)
    revision = base.config._commit_hash
    if saved:
        encoder = PeftModel.from_pretrained(base, DIRECTORY)
    else:
        encoder = get_peft_model(base, LoraConfig(task_type=TaskType.FEATURE_EXTRACTION,
            r=8, lora_alpha=16, lora_dropout=.05, target_modules=["query", "value"], revision=revision))

    class Judge(torch.nn.Module):
        def __init__(self):
            super().__init__()
            self.encoder = encoder
            self.sufficiency = torch.nn.Linear(base.config.hidden_size, 1)
            self.scale = torch.nn.Parameter(torch.tensor(10.))
            self.bias = torch.nn.Parameter(torch.tensor(-5.))

        def embed(self, texts, device):
            if any(len(t) > 16_384 for t in texts):
                raise ValueError("input_too_long")
            tokens = tokenizer(texts, padding=True, truncation=False, return_tensors="pt")
            if tokens["input_ids"].shape[1] > 128:
                raise ValueError("input_too_long")
            tokens = {k: v.to(device) for k, v in tokens.items()}
            hidden = self.encoder(**tokens).last_hidden_state
            mask = tokens["attention_mask"].unsqueeze(-1)
            pooled = (hidden * mask).sum(1) / mask.sum(1).clamp(min=1)
            return torch.nn.functional.normalize(pooled, dim=-1)

        def score(self, requests, candidates):
            return self.scale.clamp(1., 50.) * (requests @ candidates.T) + self.bias

    model = Judge()
    if saved:
        heads = load_file(str(DIRECTORY / "heads.safetensors"))
        if set(heads) != {"sufficiency.weight", "sufficiency.bias", "scale", "bias"} or any(
                not torch.isfinite(value).all() for value in heads.values()):
            raise ValueError("invalid_judgment_heads")
        model.load_state_dict(heads, strict=False)
    return model, tokenizer, revision


def train(epochs):
    import torch
    from safetensors.torch import save_file
    torch.manual_seed(42)
    random.seed(42)
    torch.set_num_threads(8)
    device = "cuda" if torch.cuda.is_available() else "cpu"
    model, tokenizer, revision = components()
    model.to(device)
    data = json.loads((HERE / "data.json").read_text(encoding="utf-8"))
    kinds = list(PROFILES)
    descriptions = [candidate_text({"description": PROFILES[k], "capabilities": [k]}) for k in kinds]
    rows = [(text, kinds.index(k) if k in kinds else -1) for k, group in data.items() for text in group["train"]]
    optimizer = torch.optim.AdamW([
        {"params": [p for p in model.encoder.parameters() if p.requires_grad], "lr": 2e-4},
        {"params": list(model.sufficiency.parameters()), "lr": 2e-2},
        {"params": [model.scale, model.bias], "lr": 1e-2},
    ])
    started = time.perf_counter()
    for epoch in range(epochs):
        model.train()
        random.shuffle(rows)
        losses = []
        for offset in range(0, len(rows), 8):
            batch = rows[offset:offset+8]
            optimizer.zero_grad(set_to_none=True)
            request = model.embed([text for text, _ in batch], device)
            candidates = model.embed(descriptions, device)
            logits = model.score(request, candidates)
            target = torch.tensor([y for _, y in batch], device=device)
            known = target >= 0
            relevance = torch.zeros_like(logits)
            relevance[known, target[known]] = 1
            loss = torch.nn.functional.binary_cross_entropy_with_logits(logits, relevance,
                pos_weight=torch.tensor(3., device=device))
            if known.any():
                loss = loss + torch.nn.functional.cross_entropy(logits[known], target[known])
            sufficient = model.sufficiency(request).squeeze(-1)
            loss = loss + torch.nn.functional.binary_cross_entropy_with_logits(sufficient, known.float())
            if not torch.isfinite(loss):
                raise RuntimeError("non_finite_loss")
            loss.backward()
            torch.nn.utils.clip_grad_norm_(model.parameters(), 1.)
            optimizer.step()
            losses.append(float(loss.detach()))
        print(json.dumps({"epoch": epoch+1, "loss": sum(losses)/len(losses)}), flush=True)
    DIRECTORY.mkdir(parents=True, exist_ok=True)
    model.encoder.save_pretrained(DIRECTORY)
    tokenizer.save_pretrained(DIRECTORY)
    save_file({k: v.detach().cpu().contiguous() for k, v in model.state_dict().items()
               if not k.startswith("encoder.")}, str(DIRECTORY / "heads.safetensors"))
    manifest = {"model": BASE, "revision": revision, "calibrated": False, "epochs": epochs,
                "max_tokens": 128, "kind": "candidate_conditioned_dual_encoder",
                "seed": 42, "dataset_sha256": hashlib.sha256((HERE / "data.json").read_bytes()).hexdigest()}
    (DIRECTORY / "manifest.json").write_text(json.dumps(manifest, indent=2), encoding="utf-8")
    model.eval()
    details = []
    with torch.inference_mode():
        candidates = model.embed(descriptions, device)
        for kind, group in data.items():
            for text in group["test"]:
                encoded = model.embed([text], device)
                probs = model.score(encoded, candidates).sigmoid()[0]
                details.append({"request": text, "expected": kind, "predicted": kinds[int(probs.argmax())],
                                "sufficiency": float(model.sufficiency(encoded).sigmoid()[0, 0]),
                                "scores": dict(zip(kinds, probs.cpu().tolist()))})
    known = [d for d in details if d["expected"] != "clarify"]
    result = {**manifest, "train_requests": len(rows), "development_requests": len(details),
              "top1": sum(d["expected"] == d["predicted"] for d in known)/len(known),
              "rankable_requests": len(known), "seconds": time.perf_counter()-started, "details": details}
    (HERE / "result-judgments.json").write_text(json.dumps(result, ensure_ascii=False, indent=2), encoding="utf-8")
    print(json.dumps({k: v for k, v in result.items() if k != "details"}), flush=True)


def judge(state):
    import torch
    torch.set_num_threads(4)
    model, _, _ = components(saved=True)
    model.eval()
    result = {"basis": state, "scorer": "pado-dual-encoder-v2-uncalibrated", "sufficiency": [], "scores": []}
    with torch.inference_mode():
        embeddings = {}
        for candidate in state["candidates"]:
            try:
                embeddings[candidate["id"]] = model.embed([candidate_text(candidate)], "cpu")
            except ValueError:
                continue
        for task in state["tasks"]:
            if task["status"] not in {"pending", "failed"}:
                continue
            try:
                request = model.embed([request_text(state, task)], "cpu")
            except ValueError:
                continue
            result["sufficiency"].append({"task": task["id"], "sufficient": float(model.sufficiency(request).sigmoid()[0, 0])})
            for candidate, encoded in embeddings.items():
                result["scores"].append({"task": task["id"], "candidate": candidate,
                    "suitability": float(model.score(request, encoded).sigmoid()[0, 0])})
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--epochs", type=int, default=20)
    args = parser.parse_args()
    if args.epochs < 1:
        parser.error("epochs must be positive")
    train(args.epochs)
