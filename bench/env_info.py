"""Records what the run measured: Pado's commit, the CLIs' versions, the date (results/env.json)."""
import datetime
import json

from common import PADO_CLI, RESULTS, sh

def first(args):
    try:
        code, out, err = sh(args, timeout=60)
        return (out or err).strip().splitlines()[0]
    except Exception as e:  # noqa: BLE001
        return f"? {e}"

env = {
    "date": datetime.datetime.now().astimezone().isoformat(timespec="seconds"),
    "pado_commit": first(["git", "rev-parse", "HEAD"]),
    "pado_cli": PADO_CLI,
    "claude": first(["claude.exe", "--version"]),
    "codex": first(["codex.cmd", "--version"]),
    "python": first(["python", "--version"]),
    "node": first(["node", "--version"]),
    "cargo": first(["cargo", "--version"]),
}
RESULTS.mkdir(exist_ok=True)
(RESULTS / "env.json").write_text(json.dumps(env, ensure_ascii=False, indent=1), encoding="utf-8")
print(env)
