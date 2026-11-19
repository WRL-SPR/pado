"""Pinned public outcome data. Never executes benchmark responses or extracts tar paths."""
import argparse
import hashlib
import json
import math
import re
import tarfile
from pathlib import Path

import requests

from router import ARTIFACTS, HERE

DATA = ARTIFACTS / "public-data"
REPO = "NPULH/LLMRouterBench"
WINDOWS = re.compile(r"\b(?:Windows|Win32|Win64|PowerShell|WSL)\b|(?i:\b(?:powershell|win32|win64|cmd\.exe|windows\s+(?:10|11|server|os))\b|\b(?:on|for|under)\s+windows\b)|\b[A-Za-z]:\\")


def get_json(url):
    response = requests.get(url, timeout=60)
    response.raise_for_status()
    return response.json()


def download():
    DATA.mkdir(parents=True, exist_ok=True)
    metadata = get_json(f"https://huggingface.co/api/datasets/{REPO}")
    revision = metadata["sha"]
    files = get_json(f"https://huggingface.co/api/datasets/{REPO}/tree/{revision}")
    info = next(f for f in files if f["path"] == "bench-release.tar.gz")
    expected = info["lfs"]["oid"]
    path = DATA / "bench-release.tar.gz"
    if not path.exists() or path.stat().st_size != info["size"]:
        temporary = path.with_suffix(".partial")
        with requests.get(f"https://huggingface.co/datasets/{REPO}/resolve/{revision}/bench-release.tar.gz", stream=True, timeout=120) as response:
            response.raise_for_status()
            with temporary.open("wb") as out:
                size = 0
                for chunk in response.iter_content(1024 * 1024):
                    size += len(chunk)
                    if size > info["size"]:
                        raise ValueError("archive_exceeds_declared_size")
                    out.write(chunk)
        temporary.replace(path)
    with path.open("rb") as archive:
        digest = hashlib.file_digest(archive, "sha256").hexdigest()
    if digest != expected:
        raise ValueError("archive_checksum_mismatch")
    license_response = requests.get(f"https://huggingface.co/datasets/{REPO}/resolve/{revision}/LICENSE", timeout=60)
    license_response.raise_for_status()
    (DATA / "LLMRouterBench-LICENSE").write_text(license_response.text, encoding="utf-8")
    manifest = {"repository": REPO, "revision": revision, "archive_sha256": digest,
                "archive_bytes": info["size"], "excluded_domain": "Windows-specific tasks",
                "multilingual_support_required": True,
                "licenses": {"benchmark_contributions": "MIT", "humaneval": "MIT", "mbpp": "CC-BY-4.0"}}
    (DATA / "source.json").write_text(json.dumps(manifest, indent=2), encoding="utf-8")
    return path


def inspect(path):
    found = {}
    with tarfile.open(path, "r:gz") as archive:
        for member in archive:
            parts = member.name.split("/")
            if len(parts) >= 3 and member.isfile() and member.name.endswith(".json"):
                dataset = parts[1]
                found[dataset] = found.get(dataset, 0) + 1
                if dataset.lower().replace("_", "") in {"humaneval", "mbpp"} and found[dataset] == 1:
                    if member.size > 50_000_000:
                        raise ValueError("oversized_member")
                    value = json.load(archive.extractfile(member))
                    record = value["records"][0]
                    print(json.dumps({"file": member.name, "header": {k:v for k,v in value.items() if k != "records"},
                                      "record": {k:str(v)[:500] for k,v in record.items()}}, ensure_ascii=False), flush=True)
    print(json.dumps(found), flush=True)


def collect(path):
    import ijson
    rows = {}
    rejected = {"windows": 0, "invalid": 0}
    provenance = []
    with tarfile.open(path, "r:gz") as archive:
        for member in archive:
            parts = member.name.split("/")
            if len(parts) < 3 or parts[1] not in {"humaneval", "mbpp"} or not member.isfile() or not member.name.endswith(".json"):
                continue
            if member.size > 1_000_000_000:
                raise ValueError("oversized_member")
            model = parts[-2]
            provenance.append({"member": member.name, "dataset": parts[1], "model": model})
            for record in ijson.items(archive.extractfile(member), "records.item", use_float=True):
                text, score = record.get("origin_query"), record.get("score")
                if not isinstance(text, str) or not text.strip() or type(score) not in (int, float) or score not in (0, 1):
                    rejected["invalid"] += 1
                    continue
                if WINDOWS.search(text):
                    rejected["windows"] += 1
                    continue
                # Only initial request is retained. No prediction, gold solution, tests or raw_output.
                group = hashlib.sha256(" ".join(text.split()).encode("utf-8")).hexdigest()
                row = rows.setdefault(group, {"id": group, "request": text, "datasets": [], "outcomes": {}})
                if parts[1] not in row["datasets"]:
                    row["datasets"].append(parts[1])
                outcome = row["outcomes"].setdefault(model, {"successes": 0, "attempts": 0, "costs": []})
                outcome["successes"] += int(score)
                outcome["attempts"] += 1
                cost = record.get("cost")
                # Zero is commonly an unavailable provider price, not evidence of free inference.
                if type(cost) in (float, int) and math.isfinite(cost) and cost > 0:
                    outcome["costs"].append(cost)
    counts = {"train": 0, "validation": 0, "test": 0}
    with (DATA / "outcomes.jsonl").open("w", encoding="utf-8") as out:
        for key, row in sorted(rows.items()):
            bucket = int(key[:8], 16) % 10
            row["split"] = "test" if bucket == 0 else "validation" if bucket == 1 else "train"
            counts[row["split"]] += 1
            out.write(json.dumps(row, ensure_ascii=False) + "\n")
    summary = {"groups": len(rows), "splits": counts,
               "observed_attempts": sum(o["attempts"] for row in rows.values() for o in row["outcomes"].values()),
               "models": sorted({m for row in rows.values() for m in row["outcomes"]}),
               "excluded": rejected, "members": provenance,
               "source": json.loads((DATA / "source.json").read_text()),
               "feature_fields": ["request"], "outcome_fields": ["successes", "attempts", "costs"]}
    (HERE / "result-public-data.json").write_text(json.dumps(summary, ensure_ascii=False, indent=2), encoding="utf-8")
    print(json.dumps({k:v for k,v in summary.items() if k not in {"members", "source"}}, ensure_ascii=False), flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("command", choices=["inspect", "collect"])
    args = parser.parse_args()
    path = download()
    (inspect if args.command == "inspect" else collect)(path)
