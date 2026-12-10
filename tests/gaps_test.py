import json, subprocess, sys, os, re, tempfile, shutil
exe, base = sys.argv[1], sys.argv[2]
ok = True
def check(name, cond, extra=""):
    global ok
    print(("PASS " if cond else "FAIL ") + name, "" if cond else extra)
    ok = ok and cond
work = tempfile.mkdtemp(prefix="aib-gaps-")
class S:
    def __init__(self):
        env = dict(os.environ, AIB_PROFILE="temp", AIB_DASHBOARD_PORT="off", AIB_EVIDENCE="off", AIB_DEV="1")
        env.pop("AIB_VISION", None)
        self.p = subprocess.Popen([exe, "mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8", env=env, cwd=work)
        self.n = 0
        self.rpc("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "0"}})
    def rpc(self, method, params=None):
        self.n += 1
        self.p.stdin.write(json.dumps({"jsonrpc": "2.0", "method": method, "params": params or {}, "id": self.n}) + "\n"); self.p.stdin.flush()
        return json.loads(self.p.stdout.readline())["result"]
    def tool(self, _tool, **a):
        r = self.rpc("tools/call", {"name": _tool, "arguments": a})
        return r, "".join(c["text"] for c in r["content"] if c["type"] == "text")
    def close(self): self.p.kill()

v = S()
page = base + "/gapspage.html"
v.tool("open", url=page)

# ---- target: role, within ----
r, c = v.tool("click", target={"role": "button", "text": "Save"})
check("target role+text clicks", not r.get("isError") and "saved" in c, c)
r, c = v.tool("click", target={"text": "Delete", "within": "#b"})
check("target text within a section", not r.get("isError") and "deleted B" in c, c)
r, c = v.tool("click", target={"role": "button", "text": "Delete", "within": "#a"})
check("target role+text within", not r.get("isError") and "deleted A" in c, c)
r, c = v.tool("type", target={"role": "textbox", "within": "#b"}, text="zed")
check("target role within (textbox)", not r.get("isError"), c)
r, c = v.tool("check", target={"role": "textbox", "within": "#b"}, value="zed")
check("the text went into card B's field", c.startswith("PASS") or "PASS" in c, c)
r, c = v.tool("check", target={"role": "textbox", "within": "#a"}, value="")
check("and card A's field is untouched", "PASS" in c, c)
r, c = v.tool("click", target={"text": "Delete"})
check("ambiguous without within is an error that lists both", r.get("isError") and "matches 2 elements" in c, c)
r, c = v.tool("click", target={"role": "button", "text": "Delete", "nth": 2})
check("nth picks the second", not r.get("isError") and "deleted B" in c, c)
r, c = v.tool("click", target={"role": "button"})
check("role alone lists candidates", r.get("isError") and "matches" in c and "Save" in c, c)
r, c = v.tool("click", target={"role": "bu tton"})
check("bad role refused", r.get("isError") and "role must be" in c, c)
r, c = v.tool("click", target={"text": "Delete", "within": "#nope"})
check("within that matches nothing says so", r.get("isError") and "within" in c, c)
r, c = v.tool("click", target={"text": "Delete", "within": "###"})
check("within with a bad selector says so", r.get("isError") and "valid CSS selector" in c, c)
r, c = v.tool("click", target={"role": "link", "text": "Top"})
check("role link", not r.get("isError"), c)
r, c = v.tool("click", target={"role": "checkbox"})
check("role checkbox", not r.get("isError"), c)
r, c = v.tool("click", target={"testid": "x", "role": "button"})
check("testid together with role is refused", r.get("isError") and "needs one of" in c, c)

# ---- wait_for: kind, nth, role, within ----
r, c = v.tool("wait_for", target={"role": "button", "text": "Late button"}, until="visible", timeout=3000)
check("wait_for role+text", c.startswith("PASS"), c)
v.tool("open", url=page)
r, c = v.tool("wait_for", target={"text": "Late button", "kind": "button"}, until="visible", timeout=3000)
check("wait_for kind", c.startswith("PASS"), c)
r, c = v.tool("wait_for", target={"role": "button", "text": "Delete", "within": "#a"}, until="visible", timeout=1000)
check("wait_for within", c.startswith("PASS"), c)
r, c = v.tool("wait_for", target={"role": "button", "text": "Delete", "nth": 2}, until="visible", timeout=1000)
check("wait_for nth 2 exists", c.startswith("PASS"), c)
r, c = v.tool("wait_for", target={"role": "button", "text": "Delete", "nth": 3}, until="present", timeout=500)
check("wait_for nth 3 does not", c.startswith("TIMEOUT") and "0 matches" in c, c)
r, c = v.tool("wait_for", target={"text": "Delete", "within": "#b"}, until="gone", timeout=500)
check("wait_for within gone is false while it is there", c.startswith("TIMEOUT"), c)
r, c = v.tool("wait_for", target={"role": "tab"}, until="gone", timeout=500)
check("wait_for a role nothing has is gone", c.startswith("PASS"), c)
r, c = v.tool("wait_for", target={"role": "x y"}, timeout=500)
check("wait_for bad role refused", r.get("isError") and "role must be" in c, c)

# ---- export: role / within / save_to ----
v.tool("export_test", clear=True)
v.tool("open", url=page)
v.tool("click", target={"role": "button", "text": "Delete", "within": "#a"})
v.tool("wait_for", target={"role": "button", "text": "Save"}, until="visible", timeout=1000)
r, js = v.tool("export_test")
check("export: within + role", "page.locator('#a').getByRole('button', { name: 'Delete' })" in js, js)
check("export: role in wait_for", "page.getByRole('button', { name: 'Save' })" in js, js)
r, c = v.tool("export_test", save_to="out/gaps.spec.ts", name="gaps")
f = os.path.join(work, "out", "gaps.spec.ts")
check("save_to writes the file", not r.get("isError") and "Saved the Playwright test" in c and os.path.exists(f), c)
body = open(f, encoding="utf-8").read() if os.path.exists(f) else ""
check("the file is the script, without the fence", body.startswith("// Generated by aib") and "```" not in body and "test('gaps'" in body, body[:200])
r, c = v.tool("export_test", save_to="out/gaps.spec.ts")
check("save_to refuses to replace", r.get("isError") and "already exists" in c, c)
r, c = v.tool("export_test", save_to="out/gaps.spec.ts", overwrite=True)
check("overwrite=true replaces", not r.get("isError"), c)
for bad in ("../x.spec.ts", "/abs.spec.ts", "a.txt", ".hid/x.spec.ts", "C:\\x.spec.ts", "out/../../y.spec.ts"):
    r, c = v.tool("export_test", save_to=bad)
    check(f"save_to refuses {bad}", r.get("isError") and "save_to must be" in c, c)
check("nothing escaped the folder", not os.path.exists(os.path.join(os.path.dirname(work), "x.spec.ts")))

# ---- response body after navigation ----
v.tool("open", url=base + "/bodypage.html")
v.tool("wait_for", has_text="got 42", timeout=5000)
v.tool("open", url=base + "/visualpage.html")
r, c = v.tool("network", contains="data.json")
m = re.search(r"#(\d+)", c)
check("the request is still listed after navigating", m is not None and "data.json" in c, c)
r, c = v.tool("network", id=int(m.group(1))) if m else (None, "")
check("its body is still readable after navigating away", '"answer": 42' in c, c)

# ---- storage: indexeddb, caches ----
v.tool("open", url=base + "/idbpage.html")
v.tool("wait_for", has_text="ready", timeout=8000)
r, c = v.tool("storage", kind="indexeddb")
check("indexeddb: database, version, stores", "appdb (version 3)" in c and "users: 2 records, keyPath id" in c and "tokens: 1 record" in c, c)
check("indexeddb: indexes and keys", "indexes [byName]" in c and "first keys 1, 2" in c, c)
check("indexeddb: secret-looking store keeps its keys hidden", re.search(r"tokens: 1 record.*hidden", c) is not None, c)
check("indexeddb: contents not shown by default", "ann" not in c and "tok-secret-xyz" not in c and "reveal=true" in c, c)
r, c = v.tool("storage", kind="indexeddb", reveal=True)
check("reveal shows the first record", '"ann"' in c or "ann" in c, c)
r, c = v.tool("storage", kind="indexeddb", contains="nothing-like-this")
check("indexeddb filter", "(0 databases)" in c, c)
r, c = v.tool("storage", kind="caches")
check("caches: cache and entries", "Cache Storage (1)" in c and "v1  1 entries" in c and "Service workers (0)" in c, c)
r, c = v.tool("storage")
check("all includes indexeddb and caches when there are some", "IndexedDB (1 database)" in c and "Cache Storage (1)" in c and "Cookies" in c, c)
v.tool("open", url="http://localhost:" + base.rsplit(":", 1)[1] + "/gapspage.html")
r, c = v.tool("storage")
check("all stays quiet when this origin has none", "IndexedDB" not in c and "Cache Storage" not in c and "Cookies" in c, c)
r, c = v.tool("storage", kind="indexeddb")
check("an explicit kind says there are none", "IndexedDB (0 databases)" in c, c)
r, c = v.tool("storage", kind="bogus"); check("bad kind refused", r.get("isError") and "indexeddb" in c, c)

v.close()
shutil.rmtree(work, ignore_errors=True)
print("ALL PASS" if ok else "SOME FAILED")
sys.exit(0 if ok else 1)
