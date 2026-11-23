"""Writes bench/LABELS.md: every planted result, its label and why, for a person to check."""
from common import HERE
from tasks import BUNDLES, TASKS


def cell(text):
    return text.replace("|", r"\|")


out = ["# 심은 결과의 라벨과 근거", "", "`python bench/labels_md.py`가 `tasks/`에서 만들어요. 라벨은 실행 전에 고정했고 `validate.py`가 oracle·과제 규칙으로 한 번 더 확인해요(PROTOCOL §2.3).", ""]
for b, name in BUNDLES.items():
    out += [f"## {b} {name}", "", "| 과제 | 지시문 | 후보 | 라벨 | 함정 | 근거 |", "|---|---|---|---|---|---|"]
    for tid, t in TASKS.items():
        if t["bundle"] != b:
            continue
        for i, (n, c) in enumerate(t["seeded"].items()):
            out.append(f"| {tid if i == 0 else ''} | {cell(t['prompt']) if i == 0 else ''} | {n} | {c['label']} | {c['trap'] or '-'} | {cell(c['why'])} |")
    out.append("")
(HERE / "LABELS.md").write_text("\n".join(out), encoding="utf-8")
print("wrote LABELS.md")
