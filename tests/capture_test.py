"""Check actual viewport backend and JPEG output. Run in tests/run_all.py's isolated home."""
import base64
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


def check_viewport_crop(headed):
    name = f"shot-no-scroll-{int(headed)}"
    env = dict(os.environ, AIB_DEV="1", AIB_HEADED=str(int(headed)), AIB_PROFILE="temp",
               AIB_VISION="1", AIB_EVIDENCE="off")

    def cli(*args, binary=False):
        return subprocess.run([exe, "--session", name, *args], env=env,
                              capture_output=True, encoding=None if binary else "utf8", timeout=35)

    try:
        page = cli("open", base + "/capture-viewport.html").stdout
        visible = re.search(r"\[(\d+) image 160x160", page)[1]
        below = re.search(r"\[(\d+) image 180x180", page)[1]
        shot = cli("screenshot", visible, "--viewport-only")
        assert shot.returncode == 0, shot.stderr
        saved = Path(re.search(r"picture saved: (.+?)\]", shot.stdout)[1])
        data = saved.read_bytes()
        assert data.startswith(b"\xff\xd8") and data.endswith(b"\xff\xd9")
        files = set(saved.parent.iterdir())
        raw = cli("screenshot", visible, "--viewport-only", "--no-marks", "--image-stdout", binary=True)
        assert raw.returncode == 0 and raw.stdout.startswith(b"\xff\xd8") and raw.stdout.endswith(b"\xff\xd9"), raw.stderr
        media = ("media", "--kind", "image", "--image-stdout", "--contains")
        raw = cli(*media, "登录二维码", binary=True)
        expected = cli("evaluate", "document.querySelector('img[alt]:not([hidden])').src.split(',')[1]")
        assert raw.returncode == 0, raw.stderr
        assert expected.returncode == 0, expected.stderr
        assert raw.stdout == base64.b64decode(expected.stdout.splitlines()[0].strip().strip('"'))
        assert cli(*media, "二维码", binary=True).returncode != 0
        assert cli(*media, "登录二维码", "--save-to", "unused", binary=True).returncode != 0
        assert set(saved.parent.iterdir()) == files
        assert cli("screenshot", below, "--viewport-only").returncode != 0
        position = cli("evaluate", "window.scrollY + window.captureScrollEvents")
        assert position.returncode == 0 and position.stdout.splitlines()[0].strip() == "0", (position.stdout, position.stderr)
    finally:
        cli("stop")


exercise("shot-headless", False)
if os.name == "nt":
    exercise("shot-auto", True)
    exercise("shot-forced", True, True)
    check_viewport_crop(True)
check_viewport_crop(False)
print("ALL PASS")
