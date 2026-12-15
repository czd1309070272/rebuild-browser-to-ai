"""Plugin lifecycle and isolation. Only the test home is touched."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

exe, base = sys.argv[1:3]


def cli(*args, fail=False):
    r = subprocess.run([exe, "plugin", *args], cwd=root, env=env, timeout=15,
                       capture_output=True, text=True, encoding="utf-8")
    assert (r.returncode != 0) == fail, (args, r.stderr, r.stdout)
    if not fail:
        return json.loads(r.stdout)


with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp)
    env = dict(os.environ, AIB_HOME=str(root / "home"))
    cli("init", "sample")
    source = root / "sample" / "main.js"
    original = source.read_text(encoding="utf8")
    manifest = root / "sample" / "plugin.json"
    meta = json.loads(manifest.read_text(encoding="utf8"))
    first = cli("test", "sample")["digest"]
    cli("install", "sample", "--digest", "wrong", fail=True)
    cli("install", "sample", "--digest", first)
    assert cli("discover") == []
    cli("enable", "sample@0.1.0")
    assert cli("discover", "--component", "cascader")[0]["id"] == "sample"
    assert not cli("discover", "--component", "canvas")
    cli("pin", "sample")
    for version, src in [("0.2.0", "function plan(){return process.env}"),
                         ("0.2.1", "function plan(){while(true){}}"),
                         ("0.2.2", "function plan(x){return x.input.map(()=>1)}")]:
        source.write_text(src, encoding="utf8")
        meta["version"] = version
        manifest.write_text(json.dumps(meta), encoding="utf8")
        cli("test", "sample", fail=True)
        assert cli("report", "sample@" + version)[0]["detail"]["pass"] is False
    meta["version"] = "0.3.0"
    manifest.write_text(json.dumps(meta), encoding="utf8")
    source.write_text(original, encoding="utf8")
    new = cli("test", "sample", "--parent", "0.2.2")["digest"]
    cli("install", "sample", "--digest", new)
    cli("enable", "sample@0.3.0", fail=True)
    cli("unpin", "sample")
    cli("enable", "sample@0.3.0")
    assert cli("rollback", "sample", "--to", "0.1.0")["after"] == first
    assert cli("history", "sample")[-1]["op"] == "rollback"
    (root / "home" / "plugins" / "objects" / first).write_text("modified")
    cli("inspect", "sample", fail=True)
print("ALL PASS")
