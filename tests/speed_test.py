"""Observe browser event times across independent daemons and live settings."""
from concurrent.futures import ThreadPoolExecutor
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import time

exe, base = sys.argv[1:3]
with tempfile.TemporaryDirectory() as tmp:
    policy = Path(tmp) / "speed.json"
    sessions = ["pace1", "pace2"]

    def run(name, *args, fail=False):
        env = dict(os.environ, AIB_HOME=tmp)
        p = subprocess.run([exe, "--session", name, *args], env=env, timeout=20,
                           capture_output=True, text=True, encoding="utf8")
        assert (p.returncode != 0) == fail, (args, p.stdout, p.stderr)
        return p.stdout

    def stamp(name):
        run(name, "click", ids[name])
        return [int(v) for v in re.findall(r"stamp=(\d+)", run(name, "read"))]

    ids = {}
    try:
        for name in sessions:
            page = run(name, "open", base + "/speed.html")
            ids[name] = re.search(r"\[(\d+) ", page)[1]
        policy.write_text('{"perSecond":2}')
        with ThreadPoolExecutor(2) as pool:
            # Two jobs may share one session. Read the event history once both finish.
            list(pool.map(lambda name: run(name, "click", ids[name]), sessions * 2))
        times = sorted(int(v) for name in sessions for v in re.findall(r"stamp=(\d+)", run(name, "read")))
        assert len(times) == 4, times
        print("shared clock", times)
        assert all(b - a >= 498 for a, b in zip(times, times[1:]))
        policy.write_text("invalid")
        run(sessions[0], "click", ids[sessions[0]], fail=True)
        assert "stamp=" in run(sessions[0], "read")
        policy.write_text('{"perSecond":0}')
        assert stamp(sessions[0])[-1] > times[-1]
    finally:
        for name in sessions:
            run(name, "stop")
        # stop acknowledges before Chrome exits, while the daemon still owns its lock.
        for lock in (Path(tmp) / "daemon").glob("*.lock"):
            end = time.monotonic() + 10
            while True:
                try:
                    lock.unlink(missing_ok=True)
                    break
                except PermissionError:
                    if time.monotonic() >= end:
                        raise
                    time.sleep(0.05)
print("ALL PASS")
