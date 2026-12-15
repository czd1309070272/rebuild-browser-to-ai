"""Use a disposable signing identity. No real plugin database or SSH profile is accessed."""
import hashlib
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
    sign = ["sign", "--key", key, "--identity", "test", "--signers", signers]
    subprocess.check_output(cmd + sign + ["--initial"])
    second = cmd[:-1] + [root / "second.json"] + sign
    previous = ["--previous-checkpoint", cmd[-1]]

    def refused(command, reason):
        result = subprocess.run(command, capture_output=True)
        assert result.returncode and reason in result.stderr, result.stderr

    refused(cmd[:-1] + [db.parent / "bad.json"] + sign + ["--initial"], b"separate")
    refused(second, b"--initial")
    refused(second + ["--initial"], b"already initialized")
    refused(second + previous + ["--identity", "wrong"], b"failed")
    subprocess.check_output(candidate, env=env)
    state = json.loads(subprocess.check_output(verify))
    assert state["signed_through"] < state["count"]
    subprocess.check_output(second + previous)
    third = cmd[:-1] + [root / "third.json"] + sign
    refused(third + previous, b"stale")
    rotate = third + ["--previous-checkpoint", root / "second.json"]
    conn = sqlite3.connect(db)
    body = json.loads(conn.execute("SELECT body FROM events ORDER BY seq DESC LIMIT 1").fetchone()[0])
    body["changed"] = True
    raw = json.dumps(body)
    conn.execute("UPDATE events SET body=?,hash=? WHERE seq=?",
                 (raw, hashlib.sha256(raw.encode()).hexdigest(), state["count"]))
    conn.commit()
    refused(rotate, b"replaced")
    refused(cmd[:-1] + [root / "second.json"] + verify[len(cmd):], b"replaced")
    conn.execute("DELETE FROM events WHERE seq >= ?", (state["signed_through"],))
    conn.commit()
    conn.close()
    refused(rotate, b"truncated")
    assert not (root / "third.json").exists()
    result = subprocess.run(verify, capture_output=True)
    assert result.returncode and b"truncated" in result.stderr, result.stderr
print("ALL PASS")
