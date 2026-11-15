"""Merge MiniLM's trained adapter and export a standalone INT8 ONNX classifier."""
import json
import shutil
from pathlib import Path

from router import ARTIFACTS, HERE, LABELS, MODELS, load_base


def main():
    import torch
    from peft import PeftModel
    from onnxruntime.quantization import QuantType, quantize_dynamic

    adapter = ARTIFACTS / "minilm"
    config = json.loads((adapter / "adapter_config.json").read_text())
    base, tokenizer = load_base("minilm", config.get("revision"))
    model = PeftModel.from_pretrained(base, adapter).merge_and_unload().eval()
    model.set_attn_implementation("eager")
    output = ARTIFACTS / "onnx"
    output.mkdir(parents=True, exist_ok=True)
    tokenizer.save_pretrained(output)

    class Logits(torch.nn.Module):
        def __init__(self, backbone):
            super().__init__()
            self.backbone = backbone

        def forward(self, input_ids, attention_mask, token_type_ids):
            return self.backbone(input_ids=input_ids, attention_mask=attention_mask,
                                 token_type_ids=token_type_ids).logits

    inputs = tokenizer("이 변경을 검토해줘", return_tensors="pt")
    names = ["input_ids", "attention_mask", "token_type_ids"]
    with torch.inference_mode():
        torch.onnx.export(Logits(model), tuple(inputs[n] for n in names), str(output / "model.onnx"),
                          input_names=names, output_names=["logits"], opset_version=17,
                          dynamic_axes={**{n: {0: "batch", 1: "sequence"} for n in names},
                                        "logits": {0: "batch"}}, dynamo=False)
    quantize_dynamic(str(output / "model.onnx"), str(output / "model.int8.onnx"),
                     weight_type=QuantType.QInt8, per_channel=True,
                     op_types_to_quantize=["MatMul", "Gemm", "Gather"])
    manifest = {"model": MODELS["minilm"], "revision": config.get("revision"), "labels": LABELS,
                "max_tokens": 128, "threshold": 0.8, "license": "Apache-2.0",
                "status": "experimental_proposals_only", "modification": "Pado intent classification LoRA, 2026-11-15"}
    (output / "manifest.json").write_text(json.dumps(manifest, ensure_ascii=False, indent=2), encoding="utf-8")
    shutil.copyfile(HERE / "NOTICE", output / "NOTICE")
    shutil.copyfile(HERE / "LICENSE-BASE", output / "LICENSE-BASE")
    print(json.dumps({p.name: p.stat().st_size for p in output.glob("*.onnx")}))


if __name__ == "__main__":
    main()
