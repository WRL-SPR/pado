"""Standalone, non-generating ONNX encoder + sufficiency head for the Rust planner."""
import json
import shutil

from judgments import DIRECTORY, components
from router import HERE


def main():
    import torch
    from onnxruntime.quantization import QuantType, quantize_dynamic
    model, tokenizer, _ = components(saved=True)
    encoder = model.encoder.merge_and_unload().eval()
    encoder.set_attn_implementation("eager")
    output = DIRECTORY / "onnx"
    output.mkdir(exist_ok=True)
    tokenizer.save_pretrained(output)

    class Export(torch.nn.Module):
        def __init__(self):
            super().__init__()
            self.encoder = encoder
            self.sufficiency = model.sufficiency

        def forward(self, input_ids, attention_mask, token_type_ids):
            hidden = self.encoder(input_ids=input_ids, attention_mask=attention_mask,
                                  token_type_ids=token_type_ids).last_hidden_state
            mask = attention_mask.unsqueeze(-1)
            pooled = (hidden * mask).sum(1) / mask.sum(1).clamp(min=1)
            embedded = torch.nn.functional.normalize(pooled, dim=-1)
            return embedded, self.sufficiency(embedded).sigmoid()

    inputs = tokenizer("작업을 배정해줘", return_tensors="pt")
    names = ["input_ids", "attention_mask", "token_type_ids"]
    with torch.inference_mode():
        torch.onnx.export(Export().eval(), tuple(inputs[n] for n in names), str(output / "encoder.onnx"),
            input_names=names, output_names=["embedding", "sufficiency"], opset_version=17, dynamo=False,
            dynamic_axes={**{n: {0: "batch", 1: "sequence"} for n in names},
                          "embedding": {0: "batch"}, "sufficiency": {0: "batch"}})
    quantize_dynamic(str(output / "encoder.onnx"), str(output / "encoder.int8.onnx"),
        weight_type=QuantType.QInt8, per_channel=True, op_types_to_quantize=["MatMul", "Gemm", "Gather"])
    manifest = json.loads((DIRECTORY / "manifest.json").read_text())
    manifest.update({"scale": float(model.scale.detach().clamp(1., 50.)), "bias": float(model.bias.detach()),
                     "license": "Apache-2.0", "status": "experimental"})
    (output / "manifest.json").write_text(json.dumps(manifest, indent=2), encoding="utf-8")
    shutil.copyfile(HERE / "LICENSE-BASE", output / "LICENSE-BASE")
    (output / "NOTICE").write_text((HERE / "NOTICE").read_text(encoding="utf-8") +
        "\nAdditional modification: candidate-conditioned contrastive encoder and information-sufficiency head.\n", encoding="utf-8")
    print(json.dumps({p.name: p.stat().st_size for p in output.glob("*.onnx")}))


if __name__ == "__main__":
    main()
