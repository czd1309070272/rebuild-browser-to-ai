"""Exercise only the standalone node in a blank directory, without installed AIB."""
import base64
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time

def exercise(proc):
    target = dict(workspace="local", actor="operator", gateway="local", device="node", session="trial")
    deadline = int(time.time() * 1000) + 90000

    def call(action, ident, **overrides):
        request = dict(version=1, target=target, id=ident, action=action, site="fixture", deadline_ms=deadline)
        request.update(overrides)
        proc.stdin.write(json.dumps(request).encode() + b"\n")
        proc.stdin.flush()
        reply = json.loads(proc.stdout.readline())
        assert reply["version"] == 1
        assert reply["id"] == ("" if reply["result"] == {"Err":"invalid"} else ident)
        return reply["result"]

    assert set(json.loads(call("health", "h")["Ok"])) == {"health","open","read","screenshot","close","draft"}
    assert call("open", "wrong", site="other") == {"Err":"denied"}
    assert call("open", "expired", deadline_ms=1) == {"Err":"expired"}
    assert call("open", "url", url="https://example.invalid") == {"Err":"invalid"}
    assert call("read", "missing") == {"Err":"busy"}
    t = time.monotonic()
    result = call("open", "a")
    assert result == {"Ok":"ready"}, result
    print("ready ms", round((time.monotonic() - t)*1000))
    assert call("open", "a") == {"Err":"unknown"}
    assert call("close", "a") == {"Err":"conflict"}
    assert call("open", "second") == {"Err":"busy"}
    text = call("read", "b")["Ok"]
    assert "AIB-H1" in text and "测试按钮" in text and "[" in text, text[:200]
    png = base64.b64decode(call("screenshot", "c")["Ok"], validate=True)
    assert png.startswith(b"\x89PNG\r\n\x1a\n") and png.endswith(b"IEND\xaeB`\x82")
    print("read OK, PNG bytes", len(png))
    assert call("close", "d") == {"Ok":"closed"}
    assert call("read", "after") == {"Err":"busy"}

def main():
    src = Path(sys.argv[1]).resolve().with_name("aib-node" + (".exe" if os.name == "nt" else ""))
    env = {k:v for k,v in os.environ.items() if not k.upper().startswith("AIB_")}
    with tempfile.TemporaryDirectory() as tmp:
        exe = shutil.copy2(src, tmp)
        env.update(TMP=tmp,TEMP=tmp,TMPDIR=tmp,AIB_PROFILE=str(Path(tmp)/"forbidden"))
        with subprocess.Popen([exe], cwd=tmp, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
            try:
                exercise(proc)
            finally:
                proc.stdin.close()
                proc.wait(timeout=15)
            assert proc.returncode == 0
            assert not Path(env["AIB_PROFILE"]).exists()
            assert not list(Path(tmp).glob("aib-profile-*"))
        # EOF, truncated frames and oversized input must end the process without dispatch.
        for data in (b"", b'{"action":"health"}', b"x" * 4096 + b"\n"):
            trial = subprocess.run([exe], input=data, cwd=tmp, env=env, capture_output=True, timeout=10)
            assert trial.returncode == 0 and not trial.stdout
        # Losing the pipe after opening a browser must close the temporary profile too.
        start = dict(version=1, id="eof", action="open", site="fixture",
                     deadline_ms=int(time.time()*1000)+30000,
                     target=dict(workspace="local", actor="operator", gateway="local", device="node", session="trial"))
        trial = subprocess.run([exe], input=json.dumps(start).encode()+b"\n", cwd=tmp, env=env,
                               capture_output=True, timeout=45, check=True)
        assert json.loads(trial.stdout)["result"] == {"Ok":"ready"}
        assert not list(Path(tmp).glob("aib-profile-*"))
    print("ALL PASS")

if __name__ == "__main__":
    main()
