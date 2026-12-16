import json, re, subprocess, sys, os
exe, base = sys.argv[1], sys.argv[2]
ok = True
def check(name, cond, extra=""):
    global ok
    print(("PASS " if cond else "FAIL ") + name, extra if not cond else "")
    ok = ok and cond
class S:
    def __init__(self, **env_extra):
        env = dict(os.environ, AIB_PROFILE="temp", **env_extra)
        self.p = subprocess.Popen([exe, "mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8", env=env)
        self.n = 0
        self.rpc("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "0"}})
    def rpc(self, method, params=None):
        self.n += 1
        self.p.stdin.write(json.dumps({"jsonrpc": "2.0", "method": method, "params": params or {}, "id": self.n}) + "\n"); self.p.stdin.flush()
        return json.loads(self.p.stdout.readline())["result"]
    def tool(self, name, **a):
        return self.rpc("tools/call", {"name": name, "arguments": a})
    def close(self): self.p.kill()
def text(r): return "".join(c["text"] for c in r["content"] if c["type"] == "text")

t = S()
page = text(t.tool("open", url=base + "/actiondiff.html"))
mid = int(re.search(r"\[(\d+) [^\]]*Open menu", page).group(1))
nid = int(re.search(r"\[(\d+) [^\]]*Does nothing", page).group(1))
lid = int(re.search(r"\[(\d+) [^\]]*Next page", page).group(1))

r = text(t.tool("click", id=mid))
check("click that opens a menu returns only the change", "[changed:" in r and "Menu item alpha" in r, r[:400])
check("the diff is far smaller than the page", len(r) < len(page) / 3, f"{len(r)} vs {len(page)}")
check("unchanged rows are not repeated", "Row 30" not in r, r[:400])
check("a control the menu pushed down keeps its id (not renumbered, so not in the diff)", "Does nothing" not in r, r[:400])
nid_after = int(re.search(r"\[(\d+) [^\]]*Does nothing", text(t.tool("find", query="Does nothing"))).group(1))
check("...the id it had before still names it", nid_after == nid, f"{nid} -> {nid_after}")
new_ids = [int(x) for x in re.findall(r"\[(\d+) Menu item", r)]
check("new elements get numbers after the old ones", new_ids and min(new_ids) > max(mid, nid, lid), f"{new_ids} vs {mid},{nid},{lid}")

nid = int(re.search(r"\[(\d+) [^\]]*Does nothing", text(t.tool("find", query="Does nothing"))).group(1))
lid = int(re.search(r"\[(\d+) [^\]]*Next page", text(t.tool("find", query="Next page"))).group(1))
r = text(t.tool("click", id=nid))
check("click that changes nothing says so", "nothing on the page changed" in r, r[:300])
check("...and is tiny", len(r) < 600, str(len(r)))

# ids not shown still mean what they meant: the menu item is clickable by the id the diff gave
alpha = int(re.search(r"\[(\d+) [^\]]*Menu item alpha", text(t.tool("find", query="Menu item alpha"))).group(1))
r = text(t.tool("click", id=alpha))
check("an id from a diff works", "error" not in r.lower() or "Row 1" in r, r[:200])

rid = int(re.search(r"\[(\d+) [^\]]*Reverse rows", text(t.tool("find", query="Reverse rows"))).group(1))
r = text(t.tool("click", id=rid))
check("reordered rows are not reported as no change", "nothing on the page changed" not in r and "Row 60" in r, r[:300])
lid = int(re.search(r"\[(\d+) [^\]]*Next page", text(t.tool("find", query="Next page"))).group(1))
r = text(t.tool("click", id=lid))
check("navigation returns the whole new page", "[changed:" not in r and "page2" in r.lower() or "[page 1/" in r, r[:300])
t.close()

u = S()
page = text(u.tool("open", url=base + "/actiondiff.html"))
def control(reply, label):
    return int(re.search(r"\[(\d+) [^\]]*" + label, reply)[1])
page = text(u.tool("click", id=control(page, "Open menu"), after_read=True))
check("same response contains unchanged context and new controls", "Row 30" in page and
      "Menu item alpha" in page and "[changed:" not in page and base in page)
page = text(u.tool("click", id=control(page, "Reverse rows"), after_read=True))
check("use returned ids without a second read", page.index("Row 60") < page.index("Row 1:"))
page = text(u.tool("click", id=control(page, "Next page"), after_read=True))
check("navigation preserves warning and drops old controls", "previous page" in page
      and "page2.html" in page and "Open menu" not in page)
page = text(u.tool("open", url=base + "/actiondiff.html?readback"))
first = control(page, "Account")
page = text(u.tool("type", id=first, text="field-only", after_read=True))
check("large form reads live field value", 'value="field-only"' in page and "not read again" not in page)
page = text(u.tool("click", id=control(page, "Replace field"), after_read=True))
check("observe asynchronous replacement", "Replacement" in page and "field-only" not in page, page[:600])
page = text(u.tool("type", id=control(page, "Replacement"), text="new-field", after_read=True))
check("next action uses the current control", 'value="new-field"' in page)
u.close()

o = S(AIB_ACTION_DIFF="off")
page = text(o.tool("open", url=base + "/actiondiff.html"))
mid = int(re.search(r"\[(\d+) [^\]]*Open menu", page).group(1))
r = text(o.tool("click", id=mid))
check("AIB_ACTION_DIFF=off keeps the whole page", "[changed:" not in r and "Row 30" in r, r[:200])
o.close()
print("ALL PASS" if ok else "FAILED"); sys.exit(0 if ok else 1)
