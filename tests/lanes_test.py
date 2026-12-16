"""Prove simultaneous navigation with a server barrier, not timing assumptions."""
import json, re, subprocess, sys, threading
from pathlib import Path
from concurrent.futures import ThreadPoolExecutor
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

exe = sys.argv[1]
gate = threading.Barrier(3, timeout=12)
keys = ["alpha", "beta", "gamma"]


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def do_GET(self):
        key = self.path[1:]
        if key in keys:
            try:
                gate.wait()
            except threading.BrokenBarrierError:
                return self.send_error(503)
        auth = "signed" if "demo=yes" in self.headers.get("Cookie", "") else "guest"
        self.send_response(200)
        if key == "seed":
            self.send_header("Set-Cookie", "demo=yes; Path=/; HttpOnly")
        self.send_header("Content-Type", "text/html")
        self.end_headers()
        self.wfile.write(f"<title>{key}</title><h1>view-{key}-{auth}</h1><input placeholder='field'><a target='_blank' href='/popup'>popup</a>".encode())


def run(*args, key=None, fail=False):
    command = [exe, *args, "--session", "lanetest"]
    if key:
        command.extend(["--lane", key])
    r = subprocess.run(command, capture_output=True, encoding="utf8", timeout=45)
    assert (r.returncode != 0) == fail, (command, r.stdout[:400], r.stderr)
    return r.stdout + r.stderr


def task(key):
    page = run("open", base + key, key=key)
    assert "view-" + key + "-signed" in page, page[:400]
    field = re.search(r"\[(\d+) input text", page)[1]
    run("type", field, "only-" + key, key=key)
    return run("evidence", "status", key=key)


server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
base = f"http://127.0.0.1:{server.server_port}/"
threading.Thread(target=server.serve_forever, daemon=True).start()
try:
    run("open", base + "seed")
    with ThreadPoolExecutor(3) as workers:
        trails = list(workers.map(task, keys))
    paths = [Path(re.search(r"in (.+) \(\d+ so far", t)[1]) for t in trails]
    assert len(set(paths)) == 3
    for key, path in zip(keys, paths):
        rows = [json.loads(line) for line in (path/"log.jsonl").read_text(encoding="utf8").splitlines()]
        assert len(rows) >= 2 and all(row["args"]["lane"] == key for row in rows)
        assert all(row["shot"] and (path/row["shot"]).is_file() for row in rows)
    assert "lanes 3/3 [alpha beta gamma]" in run("status")
    run("read", "--lane", "beta", key="alpha", fail=True)
    run("read", key="../bad", fail=True)
    assert "limit" in run("open", base + "four", key="four", fail=True)
    run("read", key="absent", fail=True)
    run("stop", "--all", key="alpha", fail=True)
    run("handoff", key="alpha", fail=True)
    run("resume", fail=True)
    for key in keys:
        data = run("read", key=key)
        assert f'value="only-{key}"' in data and f"view-{key}-signed" in data, data
        tabs = run("tab", "list", key=key)
        assert len(tabs.strip().splitlines()) == 1 and base + key in tabs, repr(tabs)
    assert "view-seed" in run("read")
    popup = re.search(r"\[(\d+) [^\]]*popup", run("read", key="alpha"))[1]
    run("click", popup, key="alpha")
    assert "view-popup-signed" in run("read", key="alpha")
    assert "popup" not in run("tab", "list", key="beta")
    assert "only-beta" in run("--lane", "beta", "read")
    run("stop", key="beta")
    run("tab", "switch", "1", key="alpha")
    assert "only-alpha" in run("read", key="alpha")
    assert "view-four-signed" in run("open", base + "four", key="four")
    run("read", key="beta", fail=True)
    for key in ("alpha", "gamma", "four"):
        run("stop", key=key)
    assert "view-seed" in run("read")
    print("ALL PASS")
finally:
    run("stop")
    server.shutdown()
    server.server_close()
