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
    r = rpc("tools/call", {"name": name, "arguments": a})["result"]
    return r["content"][0]["text"], r.get("isError", False)
ok = True
def check(label, cond, detail=""):
    global ok; ok &= bool(cond); print(("PASS " if cond else "FAIL ") + label, detail)
rpc("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "0"}})
rpc("notifications/initialized", notify=True)
t, _ = tool("open", url=base + "/fold.html", budget=20000)
fold = re.search(r"\[\+ list: (\d+) more items \((\d+) lines\) - expand region (\d+)\]", t)
check("episode list folded", fold is not None, fold.group(0) if fold else "")
check("  first 3 episodes kept as sample", "1.1 - Episode 1" in t and "3.1 - Episode 3" in t and "4.1 - Episode 4" not in t)
check("  57 items hidden", fold and fold.group(1) == "57")
check("adjacent recommended list (long items) NOT folded", "Recommended video number 1 " in t and "Recommended video number 30 " in t)
check("small tag list not folded", "tag8" in t)
check("heading right after the list is kept", "## Recommended" in t)
e, _ = tool("expand", region=int(fold.group(3)), budget=20000)
check("expand shows hidden episodes", "60.1 - Episode 60" in e and "Recommended" not in e)
o, _ = tool("outline")
check("outline lists sections", "§1 Fold and navigate" in o and "Section 10" in o, f"{o.count(chr(10))} lines")
sec7 = re.search(r"§(\d+) Section 7 ", o).group(1)
r, _ = tool("read", section=int(sec7))
check("read section returns just that section", "Section 7" in r and "zebracorn" in r and "Section 8" not in r and "Section 6" not in r, f"{len(r)} chars")
f, _ = tool("find", query="zebracorn")
check("find locates the keyword with its section", "1 matching lines" in f and "in ## Section 7" in f and "zebracorn" in f, f"{len(f)} chars")
f2, _ = tool("find", query="Episode 42")
check("find searches inside folded regions", "42.1 - Episode 42" in f2)
f3, _ = tool("find", query="secret zebracorn keyword")
check("find falls back to all-words", "all words" in f3 and "zebracorn" in f3)
f4, _ = tool("find", query="nothingmatcheshere")
check("find reports no match", "0 matching lines" in f4)
_, err = tool("read", section=99); check("bad section is an error", err)
p.stdin.close(); p.wait(timeout=30); print("ALL PASS" if ok else "SOME FAILED")
