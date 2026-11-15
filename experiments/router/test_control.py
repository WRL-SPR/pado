"""Real Rust boundary + durable checkpoint tests. No model inference is needed."""
import copy
import json
import os
import tempfile
import unittest
from pathlib import Path

from control import DEFAULT_POLICY, engine_call, make_plan, read_json, reserve, state_lock, transition

ENGINE = os.environ.get("PADO_DECIDE_BIN")


@unittest.skipUnless(ENGINE, "set PADO_DECIDE_BIN to the built pado-decide binary")
class ControllerTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.path = Path(self.temp.name) / "state.json"
        self.state = json.loads(Path(__file__).with_name("state.example.json").read_text(encoding="utf-8"))
        self.path.write_text(json.dumps(self.state), encoding="utf-8")
        judgments = {"basis": self.state, "scorer": "test", "sufficiency": [
            {"task": t["id"], "sufficient": .99} for t in self.state["tasks"]],
            "scores": [{"task": t["id"], "candidate": c["id"], "suitability": .99}
                       for t in self.state["tasks"] for c in self.state["candidates"]]}
        plan = engine_call(ENGINE, {"operation": "plan", "state": self.state,
                                   "judgments": judgments, "policy": DEFAULT_POLICY})
        self.report = {"judgments": judgments, "policy": DEFAULT_POLICY, "plan": plan}

    def tearDown(self):
        self.temp.cleanup()

    def test_reserve_replay_and_trusted_lifecycle(self):
        saved = reserve(ENGINE, self.path, self.report)
        self.assertEqual(saved["budget"], 7)
        self.assertEqual(read_json(self.path), saved)
        with self.assertRaisesRegex(RuntimeError, "stale_judgments"):
            reserve(ENGINE, self.path, self.report)
        task = saved["tasks"][0]
        transition(ENGINE, self.path, task["id"], task["run_id"], "started")
        review = transition(ENGINE, self.path, task["id"], task["run_id"], "unverified")
        self.assertEqual(review["tasks"][0]["status"], "review")
        done = transition(ENGINE, self.path, task["id"], task["run_id"], "verified")
        self.assertEqual(done["tasks"][0]["status"], "done")

    def test_changed_plan_and_concurrent_writer_do_not_modify_state(self):
        forged = copy.deepcopy(self.report)
        forged["plan"]["assignments"][0]["candidate"] = "invented"
        with self.assertRaisesRegex(RuntimeError, "plan_changed"):
            reserve(ENGINE, self.path, forged)
        with state_lock(self.path):
            with self.assertRaises(FileExistsError):
                reserve(ENGINE, self.path, self.report)
        self.assertEqual(read_json(self.path), self.state)

    @unittest.skipUnless(os.environ.get("PADO_ROUTER_MODEL_TEST"), "set PADO_ROUTER_MODEL_TEST=1 for local model smoke test")
    def test_real_local_model_to_rust_to_checkpoint(self):
        report = make_plan(ENGINE, self.state)
        self.assertTrue(report["plan"]["assignments"])
        for assignment in report["plan"]["assignments"]:
            task = next(t for t in self.state["tasks"] if t["id"] == assignment["task"])
            candidate = next(c for c in self.state["candidates"] if c["id"] == assignment["candidate"])
            self.assertTrue(set(task["capabilities"]) <= set(candidate["capabilities"]))
        updated = reserve(ENGINE, self.path, report)
        self.assertTrue(any(t["status"] == "reserved" for t in updated["tasks"]))
        with self.assertRaisesRegex(RuntimeError, "stale_judgments"):
            reserve(ENGINE, self.path, report)


if __name__ == "__main__":
    unittest.main()
