"""Learn observed model success from public data with a frozen multilingual encoder.

All attempts of a query share one split. Held-out outcomes never become input features.
This experiment covers known historical models, not unseen providers or agent harnesses.
"""
import argparse
import hashlib
import json
from pathlib import Path

import numpy as np

from public_data import DATA
from router import ARTIFACTS, HERE

BASE = "sentence-transformers/paraphrase-multilingual-MiniLM-L12-v2"
DIRECTORY = ARTIFACTS / "public-outcome-router"


def encode(texts):
    import torch
    from transformers import AutoModel, AutoTokenizer
    tokenizer = AutoTokenizer.from_pretrained(BASE)
    model = AutoModel.from_pretrained(BASE).eval()
    device = "cuda" if torch.cuda.is_available() else "cpu"
    model.to(device)
    chunks, owners = [], []
    for i, text in enumerate(texts):
        ids = tokenizer.encode(text, add_special_tokens=False, truncation=False)
        if len(ids) > 8192:
            raise ValueError("request_exceeds_8192_tokens")
        # Preserve the complete request; code/docstrings are not silently truncated.
        for start in range(0, max(1, len(ids)), 120):
            chunks.append(tokenizer.build_inputs_with_special_tokens(ids[start:start+120]))
            owners.append(i)
    vectors = [[] for _ in texts]
    with torch.inference_mode():
        for start in range(0, len(chunks), 32):
            batch = tokenizer.pad({"input_ids": chunks[start:start+32]}, padding=True, return_tensors="pt")
            batch = {k:v.to(device) for k,v in batch.items()}
            hidden = model(**batch).last_hidden_state
            mask = batch["attention_mask"].unsqueeze(-1)
            pooled = (hidden*mask).sum(1)/mask.sum(1).clamp(min=1)
            pooled = torch.nn.functional.normalize(pooled, dim=-1).cpu().numpy()
            for owner, vector in zip(owners[start:start+32], pooled):
                vectors[owner].append(vector)
    values = np.stack([np.mean(v, axis=0) for v in vectors])
    values /= np.maximum(np.linalg.norm(values, axis=1, keepdims=True), 1e-8)
    return values.astype(np.float32), model.config._commit_hash


def dataset():
    return [json.loads(line) for line in (DATA / "outcomes.jsonl").read_text(encoding="utf-8").splitlines()]


def evaluate(predictions, y, mask, indices, fixed, average_costs, rows, models):
    sub = predictions[indices]
    observed = mask[indices]
    complete = observed.all(1)
    # Compare routes on identical complete cases; don't count missing results as failures.
    candidate = sub.argmax(1)
    eligible = average_costs > 0
    cheap = []
    for scores, available in zip(sub, observed):
        if not available.any():
            cheap.append(-1)
            continue
        possible = eligible & available & (scores >= np.max(scores[available]) - .05)
        cheap.append(int(np.where(possible, average_costs, np.inf).argmin()) if possible.any() else -1)
    def measured_cost(selected):
        costs = []
        for index, model_index in zip(indices, selected):
            values = rows[index]["outcomes"].get(models[model_index], {}).get("costs", []) if model_index >= 0 else []
            if values:
                costs.append(float(np.mean(values)))
        return {"coverage": len(costs), "mean": float(np.mean(costs)) if costs else None}
    priced_complete = complete & (np.array(cheap) >= 0)
    return {"queries": len(indices), "complete_queries": int(complete.sum()),
            "routed_success_complete": float(y[indices, candidate][complete].mean()) if complete.any() else None,
            "fixed_success_complete": float(y[indices, fixed][complete].mean()) if complete.any() else None,
            "oracle_success_complete": float(y[indices].max(1)[complete].mean()) if complete.any() else None,
            "brier": float(((sub-y[indices])**2)[observed].mean()),
            "cost_aware_success_complete": float(y[indices, np.maximum(cheap,0)][priced_complete].mean()) if priced_complete.any() else None,
            "fixed_success_on_same_cost_aware_queries": float(y[indices,fixed][priced_complete].mean()) if priced_complete.any() else None,
            "cost_aware_queries": int(priced_complete.sum()),
            "recorded_cost": {"routed": measured_cost(candidate), "fixed": measured_cost([fixed]*len(indices)), "cost_aware": measured_cost(cheap)},
            "note": "Cost-aware route is an estimate using train-only mean costs; quality comparison uses complete cases."}


def train():
    import torch
    from safetensors.torch import save_file
    torch.manual_seed(42)
    torch.set_num_threads(4)
    rows = dataset()
    training = [row for row in rows if row["split"] == "train"]
    models = sorted(m for m in {m for row in rows for m in row["outcomes"]}
                    if sum(m in row["outcomes"] for row in training) >= .8*len(training))
    DIRECTORY.mkdir(parents=True, exist_ok=True)
    fingerprint = hashlib.sha256(json.dumps([(r["id"],r["request"]) for r in rows], ensure_ascii=False).encode()).hexdigest()
    cache = DIRECTORY / "embeddings.npz"
    if cache.exists():
        with np.load(cache, allow_pickle=False) as cached:
            if str(cached["fingerprint"]) == fingerprint:
                features, revision = cached["features"], str(cached["revision"])
            else:
                features = None
    else:
        features = None
    if features is None:
        features, revision = encode([r["request"] for r in rows])
        np.savez(cache, features=features, fingerprint=np.array(fingerprint), revision=np.array(revision))
    y, mask = np.zeros((len(rows),len(models)), dtype=np.float32), np.zeros((len(rows),len(models)), dtype=bool)
    for i, row in enumerate(rows):
        for j, name in enumerate(models):
            if name in row["outcomes"]:
                o = row["outcomes"][name]
                y[i,j] = o["successes"] / o["attempts"]
                mask[i,j] = True
    split = {name:np.array([i for i,r in enumerate(rows) if r["split"]==name]) for name in ["train","validation","test"]}
    if not models or any(len(indices) == 0 for indices in split.values()):
        raise ValueError("insufficient_split_coverage")
    rates = ((y[split["train"]]*mask[split["train"]]).sum(0)+1)/(mask[split["train"]].sum(0)+2)
    head = torch.nn.Linear(features.shape[1],len(models))
    with torch.no_grad():
        head.weight.zero_()
        head.bias.copy_(torch.from_numpy(np.log(rates/(1-rates))).float())
    x, targets, available = torch.tensor(features), torch.tensor(y), torch.tensor(mask)
    optimizer = torch.optim.Adam(head.parameters(), lr=.02)
    best, best_loss, best_step = None, float("inf"), None
    for step in range(400):
        optimizer.zero_grad(set_to_none=True)
        logits = head(x[split["train"]])
        loss = torch.nn.functional.binary_cross_entropy_with_logits(logits,targets[split["train"]],reduction="none")
        loss = loss[available[split["train"]]].mean() + .002*head.weight.square().mean()
        loss.backward()
        optimizer.step()
        if step % 10 == 0:
            with torch.inference_mode():
                predictions = head(x[split["validation"]]).sigmoid()
                score = float(((predictions-targets[split["validation"]])**2)[available[split["validation"]]].mean())
            if score < best_loss:
                best_loss, best_step = score, step+1
                best = {k:v.detach().clone() for k,v in head.state_dict().items()}
    head.load_state_dict(best)
    with torch.inference_mode():
        logits = head(x)
        # Temperature chosen on validation only; no test-driven threshold fitting.
        temperatures = [.5, 1., 2., 4.]
        temperature = min(temperatures, key=lambda t:float(((logits[split["validation"]]/t).sigmoid()-targets[split["validation"]]).square()[available[split["validation"]]].mean()))
        predictions = (logits/temperature).sigmoid().numpy()
    average_costs = np.array([np.mean([c for i in split["train"] for c in rows[i]["outcomes"].get(name,{}).get("costs",[])])
                             if any(rows[i]["outcomes"].get(name,{}).get("costs") for i in split["train"]) else 0. for name in models])
    fixed = int(rates.argmax())
    result = {"base": BASE, "revision": revision, "encoder_frozen": True, "languages": "multilingual backbone; observed outcomes are English",
              "models": models, "fixed_model": models[fixed], "validation_selected_step": best_step,
              "temperature": temperature, "max_chunk_tokens": 120, "max_request_tokens": 8192,
              "source": json.loads((DATA / "source.json").read_text()), "data_fingerprint": fingerprint,
              "splits": {k:len(v) for k,v in split.items()},
              "validation": evaluate(predictions,y,mask,split["validation"],fixed,average_costs,rows,models),
              "test": evaluate(predictions,y,mask,split["test"],fixed,average_costs,rows,models)}
    # A small retrieval baseline tests whether nearby observed tasks beat a fitted linear head.
    similarity = features @ features[split["train"]].T
    def retrieved(k, strength):
        order = np.argsort(-similarity,axis=1)[:,:k]
        distance = np.take_along_axis(similarity,order,axis=1)
        weights = np.exp((distance-distance.max(1,keepdims=True))/.05)
        neighbors_y = y[split["train"]][order]
        neighbors_mask = mask[split["train"]][order]
        denominator = (weights[:,:,None]*neighbors_mask).sum(1)+strength
        return ((weights[:,:,None]*neighbors_y*neighbors_mask).sum(1)+strength*rates)/denominator
    best_retrieval = None
    for k in [8,16,32,64,128]:
        for strength in [2,8,32]:
            values = retrieved(k,strength)
            error = float(((values[split["validation"]]-y[split["validation"]])**2)[mask[split["validation"]]].mean())
            if best_retrieval is None or error < best_retrieval[0]:
                best_retrieval = (error,k,strength,values)
    _, k, strength, values = best_retrieval
    result["retrieval"] = {"validation_selected_k":k,"validation_selected_prior_strength":strength,
        "validation":evaluate(values,y,mask,split["validation"],fixed,average_costs,rows,models),
        "test":evaluate(values,y,mask,split["test"],fixed,average_costs,rows,models)}
    save_file({k:v.contiguous() for k,v in head.state_dict().items()}, str(DIRECTORY / "head.safetensors"))
    (DIRECTORY / "manifest.json").write_text(json.dumps(result, indent=2),encoding="utf-8")
    (HERE / "result-public-outcomes.json").write_text(json.dumps(result,indent=2),encoding="utf-8")
    print(json.dumps(result,ensure_ascii=False),flush=True)


def languages():
    from safetensors.numpy import load_file
    manifest = json.loads((DIRECTORY / "manifest.json").read_text())
    groups = json.loads((HERE / "multilingual-public-eval.json").read_text(encoding="utf-8"))
    source = {r["id"]:r for r in dataset()}
    for group in groups:
        assert source[group["id"]]["split"] == "test"
        assert source[group["id"]]["request"] == group["texts"]["en"]
    entries = [(group["id"],lang,text) for group in groups for lang,text in group["texts"].items()]
    features, revision = encode([text for _,_,text in entries])
    assert revision == manifest["revision"]
    head = load_file(str(DIRECTORY / "head.safetensors"))
    logits = (features @ head["weight"].T + head["bias"])/manifest["temperature"]
    predictions = 1/(1+np.exp(-np.clip(logits,-60,60)))
    baseline = {group: (features[i],predictions[i]) for i,(group,lang,_) in enumerate(entries) if lang == "en"}
    results = {}
    for lang in sorted({lang for _,lang,_ in entries}):
        values = [(i,group) for i,(group,language,_) in enumerate(entries) if language == lang]
        results[lang] = {"requests":len(values),
            "selected_models":sorted({manifest["models"][int(predictions[i].argmax())] for i,_ in values}),
            "top1_agreement_with_english":float(np.mean([predictions[i].argmax()==baseline[group][1].argmax() for i,group in values])),
            "mean_probability_drift":float(np.mean([np.abs(predictions[i]-baseline[group][1]).mean() for i,group in values])),
            "mean_embedding_cosine":float(np.mean([features[i] @ baseline[group][0] for i,group in values]))}
    report = {"languages": results, "groups":len(groups), "translations": "assistant-authored, not independently reviewed",
              "label_policy":"English outcomes were not copied as observed success labels for translations.",
              "limits":"Consistency only, not multilingual coding success. If English picks the same model for every request, agreement is weak evidence. Small translated test-derived diagnostic, not a final benchmark."}
    (HERE / "result-public-multilingual.json").write_text(json.dumps(report,indent=2),encoding="utf-8")
    print(json.dumps(report),flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("command", choices=["train", "languages"])
    args = parser.parse_args()
    (train if args.command == "train" else languages)()
