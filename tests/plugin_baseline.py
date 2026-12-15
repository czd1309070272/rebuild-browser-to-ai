"""Optional local CLI baseline. Run from the repository root with an explicit executable path."""
import os
import re
import subprocess
import sys
import tempfile
import time

from run_all import serve


def measure(exe, count):
    with tempfile.TemporaryDirectory(prefix="aib-baseline-") as home:
        env = dict(os.environ, AIB_HOME=home, AIB_PROFILE="temp", AIB_EVIDENCE="off")
        env.pop("AIB_REMOTE", None)

        def call(*args):
            return subprocess.check_output([exe, "--session", "baseline", *args],
                                           env=env, encoding="utf-8", timeout=60)

        server, url = serve()
        try:
            page = call("open", url + "/plugin-select.html")
            target = re.search(r"\[(\d+) select", page).group(1)
            start = time.monotonic()
            selected = ["Existing"]
            for i in range(1, count + 1):
                selected.append("Member" + str(i))
                call("select", target, "|".join(selected))
            assert f"Count={count+1} retained=true submits=0" in call("read")
            print(f"{count} additions: {time.monotonic()-start:.2f}s")
        finally:
            call("stop")
            server.shutdown()
            server.server_close()
            time.sleep(0.5)  # daemon releases the Windows session lock after replying


if __name__ == "__main__":
    arg = sys.argv[2] if len(sys.argv) > 2 else "200"
    measure(sys.argv[1], 3 if arg.startswith("http://") else int(arg))
    print("ALL PASS")
