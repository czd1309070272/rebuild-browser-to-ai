"""Check actual viewport backend and JPEG output. Run in tests/run_all.py's isolated home."""
import os
import re
import subprocess
import sys
from pathlib import Path

exe, base = sys.argv[1:3]


def exercise(name, headed, force_cdp=False):
    env = dict(os.environ, AIB_CAPTURE_TRACE="1", AIB_HEADED=str(int(headed)),
               AIB_PROFILE="temp", AIB_VISION="1", AIB_EVIDENCE="off")
    env.pop("AIB_CAPTURE", None)
    if force_cdp:
        env["AIB_CAPTURE"] = "cdp"

    def cli(*args):
        return subprocess.check_output([exe, "--session", name, *args], env=env,
                                       encoding="utf8", timeout=35)

    try:
        cli("open", base + "/forms.html")
        for opt in ("--no-marks", "--grid"):
            text = cli("screenshot", opt)
            path = Path(re.search(r"picture saved: (.+?)\]", text)[1])
            data = path.read_bytes()
            assert data.startswith(b"\xff\xd8") and data.endswith(b"\xff\xd9") and len(data) > 1000
        assert "Form test" in cli("read")
        log = (Path(env["AIB_HOME"]) / "daemon" / (name + ".log")).read_text(encoding="utf8", errors="replace")
        results = re.findall(r"viewport backend=(\w+)", log)
        assert len(results) == 2, results
        if not headed or force_cdp:
            assert results == ["cdp", "cdp"], results
        elif env.get("AIB_EXPECT_WGC") == "1":
            assert results == ["wgc", "wgc"], results
        print(name, results)
    finally:
        cli("stop")


exercise("shot-headless", False)
if os.name == "nt":
    exercise("shot-auto", True)
    exercise("shot-forced", True, True)
print("ALL PASS")
