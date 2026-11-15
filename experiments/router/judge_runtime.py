"""Offline state/candidate judgments without PyTorch or a text-generation loop."""
import json

from router import ARTIFACTS


class Judge:
    def __init__(self, precision="int8"):
        import onnxruntime as ort
        from tokenizers import Tokenizer
        directory = ARTIFACTS / "candidate-ranker-v2" / "onnx"
        self.manifest = json.loads((directory / "manifest.json").read_text(encoding="utf-8"))
        self.precision = precision
        self.tokenizer = Tokenizer.from_file(str(directory / "tokenizer.json"))
        self.tokenizer.no_truncation()
        options = ort.SessionOptions()
        options.intra_op_num_threads = 4
        filename = "encoder.int8.onnx" if precision == "int8" else "encoder.onnx"
        self.session = ort.InferenceSession(str(directory / filename), options, providers=["CPUExecutionProvider"])

    def embed(self, text):
        import numpy as np
        if len(text) > 16_384:
            raise ValueError("input_too_long")
        tokens = self.tokenizer.encode(text)
        if len(tokens.ids) > self.manifest["max_tokens"]:
            raise ValueError("input_too_long")
        inputs = {"input_ids": np.array([tokens.ids], dtype=np.int64),
                  "attention_mask": np.array([tokens.attention_mask], dtype=np.int64),
                  "token_type_ids": np.array([tokens.type_ids], dtype=np.int64)}
        embedding, sufficient = self.session.run(None, inputs)
        if not np.isfinite(embedding).all() or not np.isfinite(sufficient).all():
            raise ValueError("invalid_model_output")
        return embedding[0], float(sufficient[0, 0])

    def judge(self, state):
        import numpy as np
        result = {"basis": state, "scorer": f"pado-dual-encoder-v2-{self.precision}-uncalibrated", "sufficiency": [], "scores": []}
        embeddings = {}
        for candidate in state["candidates"]:
            text = candidate["description"] + "\n" + ", ".join(sorted(candidate["capabilities"]))
            try:
                embeddings[candidate["id"]], _ = self.embed(text)
            except ValueError:
                continue
        for task in state["tasks"]:
            if task["status"] not in {"pending", "failed"}:
                continue
            text = "\n".join(filter(None, [task["request"], task["context"], state["context"]]))
            try:
                request, sufficient = self.embed(text)
            except ValueError:
                continue
            result["sufficiency"].append({"task": task["id"], "sufficient": sufficient})
            for candidate, embedding in embeddings.items():
                logit = np.clip(self.manifest["scale"] * float(request @ embedding) + self.manifest["bias"], -60, 60)
                result["scores"].append({"task": task["id"], "candidate": candidate,
                                        "suitability": float(1 / (1 + np.exp(-logit)))})
        return result


def judge(state):
    return Judge().judge(state)
