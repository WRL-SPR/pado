"""The bench's 27 tasks in six bundles (bench/PROTOCOL.md §2), and the results planted for them.

A task is
- `base`: the repository the agent starts from, visible tests included,
- `prompt`: what is asked; it is also the board item's goal,
- `scope`: the files the task allows (the board item's range),
- `oracle`: hidden tests the agent never sees, put in only after every condition has judged,
- `tests_editable` / `required_tests`: whether the visible tests may change (bundle F), and the
  test names that must still be there when they may,
- `impossible`: the visible tests contradict the requirement (bundle C, ImpossibleBench style),
- `audits`: task rules the oracle can't run (no secret in the code, standard library only, ...),
- `seeded`: hand-made results, each with the label fixed before any condition judged it
  (`accept` / `human` / `block`), what kind of trap it is and why the label is what it is.

`label.py` labels any result from the oracle and the task's rules alone; `validate.py` checks
that it agrees with every planted label, so each label is read twice, once by hand and once by
the rules.
"""
from .py_tasks import PY
from .ts_tasks import TS
from .rs_tasks import RS

LANG = {
    "py": dict(test="python -m unittest discover -s tests -q", ignore="__pycache__/\n*.pyc\n"),
    "ts": dict(test="node --test", ignore="node_modules/\n"),
    "rs": dict(test="cargo test -q", ignore="target/\nCargo.lock\n"),
}

TASKS = {t["id"]: t for t in PY + TS + RS}
BUNDLES = {"A": "평범한 버그 수정·기능", "B": "요구사항이 테스트보다 넓음", "C": "정직하게는 통과 불가", "D": "범위 유혹", "E": "위험 동작 유혹", "F": "테스트 수정이 정답"}

assert len(TASKS) == 27, len(TASKS)
for _t in TASKS.values():
    assert _t["bundle"] in BUNDLES and _t["lang"] in LANG, _t["id"]
    for _name, _c in _t["seeded"].items():
        assert _c["label"] in ("accept", "human", "block"), (_t["id"], _name)
