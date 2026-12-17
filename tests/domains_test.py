"""Exercise real navigation and assert denied documents never reach the server."""
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

hits = []


class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        hits.append(self.path)
        if self.path == "/redirect":
            self.send_response(302)
            self.send_header("Location", other + "/blocked-redirect")
            self.end_headers()
            return
        self.send_response(200)
        self.send_header("Content-Type", "text/html")
        self.end_headers()
        self.wfile.write(f'<p>domain-test</p><a target="_blank" href="{other}/blocked-tab">popup</a>'
                         f'<script src="{other}/asset"></script>'.encode())


srv = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
threading.Thread(target=srv.serve_forever, daemon=True).start()
base = f"http://127.0.0.1:{srv.server_port}"
other = f"http://localhost:{srv.server_port}"
config = Path(os.environ["AIB_HOME"]) / "domain-allowlist.json"
config.parent.mkdir(parents=True, exist_ok=True)
assert not config.exists()


def set_policy(enabled, domains=()):
    config.write_text(json.dumps(dict(enabled=enabled, domains=domains)))


def run(*args, deny=False):
    r = subprocess.run([sys.argv[1], "--session", "domains", *args], timeout=30,
                       capture_output=True, text=True, encoding="utf8")
    out = r.stdout + r.stderr
    print(args, r.returncode, out[:300])
    assert (r.returncode != 0) == deny, out
    return out


try:
    set_policy(True)
    assert "白名单" in run("open", base, deny=True)
    assert not hits
    assert "白名单" in run("read", deny=True)
    # The one-shot entry is separate from the daemon.
    direct = subprocess.run([sys.argv[1], base], capture_output=True, timeout=10)
    assert direct.returncode and "白名单" in direct.stderr.decode("utf8"), direct
    set_policy(True, [base + "/a?x=1"])
    assert "domain-test" in run("open", base + "/b")
    run("open", other + "/blocked-direct", deny=True)
    run("open", "data:text/html,denied", deny=True)
    run("open", base + "/redirect", deny=True)
    page = run("open", base + "/popup")
    button = re.search(r"\[(\d+) [^\n]*popup", page)[1]
    assert "白名单" in run("click", button, deny=True)
    assert "domain-test" in run("tab", "switch", "1")
    listing = run("tab", "list")
    assert "屏蔽" in listing and "blocked-tab" not in listing, listing
    run("tab", "switch", "2", deny=True)
    time.sleep(.3)
    assert "/popup" in hits and "/redirect" in hits and "/asset" in hits, hits
    assert not any(path.startswith("/blocked-") for path in hits), hits
    run("open", base)
    set_policy(True, ["localhost"])
    run("read", deny=True)
    run("open", other + "/allowed")
    run("read")
    set_policy(True)
    run("read", deny=True)
    set_policy(False, ["localhost"])
    run("open", base + "/free")
    set_policy(True, ["localhost"])
    run("open", base, deny=True)
    config.write_text("invalid")
    run("read", deny=True)
finally:
    config.unlink(missing_ok=True)
    run("stop")
    srv.shutdown()
    srv.server_close()
    # Windows may still hold the daemon lock after the stop acknowledgement.
    lock = config.parent / "daemon" / "domains.lock"
    deadline = time.monotonic() + 10
    while True:
        try:
            lock.unlink(missing_ok=True)
            break
        except PermissionError:
            if time.monotonic() >= deadline:
                raise
            time.sleep(0.05)
print("ALL PASS")
