"""Use a disposable signing identity. No real plugin database or SSH profile is accessed."""
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile

exe = sys.argv[1]
tool = Path(__file__).resolve().parents[1] / "scripts" / "plugin-audit.py"
with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp)
    env = dict(os.environ, AIB_HOME=tmp)
    db = root / "plugins" / "registry.sqlite"
    key = root / "test-key"
    signers = root / "test-signers"
    subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-f", key, "-N", ""], check=True)
    signers.write_text("test " + (root / "test-key.pub").read_text(), encoding="utf8")
    cmd = [sys.executable, tool, db, "--device", "fixture", "--checkpoint", root / "first.json"]
    verify = cmd + ["verify", "--identity", "test", "--signers", signers]
    candidate = [exe, "plugin", "test", "plugins/batch-select"]
    subprocess.check_output(candidate, env=env)
    subprocess.check_output(cmd + ["sign", "--key", key])
    subprocess.check_output(candidate, env=env)
    state = json.loads(subprocess.check_output(verify))
    assert state["signed_through"] < state["count"]
    conn = sqlite3.connect(db)
    conn.execute("DELETE FROM events WHERE seq >= ?", (state["signed_through"],))
    conn.commit()
    conn.close()
    result = subprocess.run(verify, capture_output=True)
    assert result.returncode and b"truncated" in result.stderr, result.stderr
print("ALL PASS")
