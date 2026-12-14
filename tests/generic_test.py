import json, re, subprocess, sys, time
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
    t = time.time(); r = rpc("tools/call", {"name": name, "arguments": a})["result"]
    return r["content"][0]["text"], int((time.time()-t)*1000), r.get("isError", False)
def url(t): return next((l for l in t.splitlines() if l.startswith("http")), "?")
ok = True
def check(label, cond, detail=""):
    global ok; ok &= bool(cond); print(("PASS " if cond else "FAIL ") + label, detail)
rpc("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "0"}})
rpc("notifications/initialized", notify=True)

t, ms, _ = tool("open", url=base + "/generic.html")
ids = lambda pat: int(re.search(pat, t).group(1))
check("duplicate links to same href collapse to one element", len(re.findall(r"\(/item/1\)", t)) == 1 and "Item one title" in t, re.findall(r".*item one.*", t, re.I)[:1])
link, btn, q = ids(r"\[(\d+) Open in new tab\]"), ids(r"\[(\d+) button: Open by script\]"), ids(r'\[(\d+) input text name="q"')

t2, ms, _ = tool("click", id=link)
check("target=_blank link: new tab followed", "popup.html?from=link" in url(t2) and "opened with ?from=link" in t2, f"{ms}ms {url(t2)}")
check("output says it switched to a new tab", t2.startswith("(opened in a new tab: now on tab 2 of 2"), t2.splitlines()[0][:90])
tabs, _, _ = tool("tab", action="list"); check("tab list shows 2 tabs", len(re.findall(r"^[* ] \d+\.", tabs, re.M)) == 2, tabs.replace("\n", " | "))
t3, _, _ = tool("tab", action="switch", index=1); check("switch back to tab 1", "generic.html" in url(t3), url(t3))
t = t3
t4, ms, _ = tool("click", id=btn)
check("window.open from script: new tab followed", "from=button" in url(t4), f"{ms}ms {url(t4)}")
tool("tab", action="switch", index=1)
t5, ms, _ = tool("type", id=q, text="hello", submit=True)
check("form target=_blank submitted with Enter: new tab followed", "q=hello" in url(t5), f"{ms}ms {url(t5)}")
tabs, _, _ = tool("tab", action="list"); print(tabs)
t6, _, e = tool("tab", action="close", index=2); check("close a tab", not e, url(t6))
t7, _, _ = tool("tab", action="switch", index=1)
check("lazy content absent before scrolling", "Comment A" not in t7)
t8, ms, _ = tool("scroll", direction="bottom")
check("scroll triggers lazy loading and returns the viewport page", "Comment A: great post" in t8, f"{ms}ms")
print(t8.splitlines()[0][:120])
t9, ms, _ = tool("scroll", direction="top"); check("scroll top returns top page", "Generic behaviours" in t9)
t, _, _ = tool("open", url=base + "/dialog.html")
t, _, _ = tool("click", id=int(re.search(r"\[(\d+) button: Open shadow dialog\]", t).group(1)))
check("modal dialog inside a 0x0 shadow host is readable", "Shadow search" in t)
t, _, _ = tool("open", url=base + "/choices.html")
check("delegated options", "option: Five (selected)" in t and "option: Twenty]" in t)
check("card stays one target", "click: Camera · Blue]" in t)
check("static and disabled cells stay plain", "Static A | Static B" in t and "click: 14" not in t)
check("large date report stays plain", "click: Report" not in t)
check("cell selection", "click: 16 (selected)" in t and "click: Seat B (selected)" in t)
check("icon class", "icon only (download)" in t)
check("mixed and explicit false", "checkbox: Partial mixed" in t and "checkbox: Override]" in t)
check("option flags", "option disabled: Locked (selected)" in t and "option: Old selection]" in t)
for target, expected in [("option: Ten", "Size Ten"), ("click: Beta", "Beta chosen"),
                         ("click: 15", "Day 15"), ("button: icon only (Next page)", "Forward"),
                         ("switch: Alerts", "switch: Alerts checked")]:
    m = re.search(r"\[(\d+) " + re.escape(target) + r"\]", t)
    if m:
        tool("click", id=int(m.group(1)))
        t, _, _ = tool("read")
    check("click " + target, m and expected in t)
switch = ids(r"\[(\d+) switch: Alerts checked\]")
_, _, error = tool("fill", fields=[{"id": switch, "value": True}])
t, _, _ = tool("read")
check("fill leaves checked switch alone", not error and "switch: Alerts checked" in t)
_, _, error = tool("fill", fields=[{"id": switch, "value": False}])
t, _, _ = tool("read")
check("fill turns switch off", not error and "switch: Alerts]" in t)
t, _, _ = tool("open", url=base + "/dynamic.html")
panel = ids(r"\[(\d+) button: Toggle panel")
action = ids(r"\[(\d+) button: Panel action")
plain = ids(r'\[(\d+) input .*?name="plain"')
owner = ids(r'\[(\d+) input [^\]]*name="owner"')
search = ids(r"\[(\d+) combobox")
news = ids(r"\[(\d+) switch: News")
tool("click", id=panel)
_, _, error = tool("click", id=action)
check("hidden id is not actionable", error)
r, elapsed, _ = tool("type", id=plain, text="Just text")
check("normal text skips result watcher", "result update" not in r and "result area" not in r, elapsed)
tool("click", id=panel)
r, _, _ = tool("read")
check("reopened panel keeps its id", f"[{action} button: Panel action]" in r, r[:500])
for value in ["slow", "instant", ""]:
    r, elapsed, _ = tool("type", id=search, text=value)
    expected = "Found " + value if value else "Filter reset"
    check("first reply contains " + expected, expected in r and "result area changed" in r, r[:500])
r, elapsed, _ = tool("type", id=search, text="idle")
check("unrelated list ignored, wait bounded", "no result update observed" in r and elapsed < 2500, r[:500])
r, _, _ = tool("type", id=owner, text="Mia")
check("custom picker waits for options", "Owner Mia" in r, r[:500])
for state in ["checked", "unchecked"]:
    r, _, _ = tool("click", id=news)
    check("toggle reports " + state, f"toggle {news}: {state}" in r, r[:500])
def repeated_ids(page):
    return re.findall(r"\[(\d+) button: Repeated\]", page)
before = repeated_ids(t)
tool("click", id=ids(r"\[(\d+) button: Rebuild rows"))
r, _, _ = tool("read")
check("full rebuild preserves ordered, distinct ids", len(set(before)) == 2 and repeated_ids(r) == before)
tool("click", id=ids(r"\[(\d+) button: Replace first row"))
r, _, _ = tool("read")
after = repeated_ids(r)
check("partial rebuild never steals the surviving id", len(after) == 2 and after[1] == before[1] and after[0] not in before)
pear = ids(r"\[(\d+) checkbox: Pear")
for action in ["added", "removed"]:
    r, _, _ = tool("click", id=pear)
    check("selection tag " + action, f"toggle {pear}: selection tag {action}" in r, r[:500])
p.stdin.close(); p.wait(timeout=30)
print("ALL PASS" if ok else "SOME FAILED")
