import json, re, subprocess, sys
exe, base = sys.argv[1], sys.argv[2]
p = subprocess.Popen([exe, "mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8")
n = 0
def rpc(method, params=None, notify=False):
    global n
    msg = {"jsonrpc": "2.0", "method": method}
    if params is not None: msg["params"] = params
    if not notify: n += 1; msg["id"] = n
    p.stdin.write(json.dumps(msg) + "\n"); p.stdin.flush()
    return None if notify else json.loads(p.stdout.readline())
def tool(name, **a):
    return rpc("tools/call", {"name": name, "arguments": a})["result"]["content"][0]["text"]
ok = True
def check(label, cond, detail=""):
    global ok; ok &= bool(cond); print(("PASS " if cond else "FAIL ") + label, detail)
rpc("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "0"}})
rpc("notifications/initialized", notify=True)
tool("open", url=base + "/flights.html?n=60")
t = tool("scroll", direction="down", amount=1)
rows = [l for l in t.splitlines() if " | " in l and "Book" in l]
check("scroll view: each flight is one row with its Book button", len(rows) >= 5, f"{len(rows)} rows")
check("scroll view: no flight is split over several lines", not any(re.fullmatch(r"\s*(SHA|PEK)\s*", l) for l in t.splitlines()))
ids = [int(m) for l in rows for m in re.findall(r"\[(\d+) (?:button|click)[^\]]*Book", l)]
check("scroll view: every row keeps a distinct control id", len(ids) == len(set(ids)) and len(ids) == len(rows), f"{len(ids)} ids")
print(len(rows), "rows")
p.stdin.close(); p.wait(timeout=15)
print("ALL PASS" if ok else "SOME FAILED"); sys.exit(0 if ok else 1)
