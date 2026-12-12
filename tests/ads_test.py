"""An ad card shaped exactly like the real ones next to it (same tag, same class) must not become
a row itself, and - the easy part to miss - its mere presence between two real cards must not stop
the run of same-shaped lines from being recognised, or the whole list loses its grouping instead of
just the one ad. This came from a real bug found while building `extract`'s list-grouping support."""
import json, subprocess, sys

exe, base = sys.argv[1], sys.argv[2]
p = subprocess.Popen([exe, "mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8")
n = 0
fails = 0


def rpc(method, params=None):
    global n
    n += 1
    p.stdin.write(json.dumps({"jsonrpc": "2.0", "id": n, "method": method, "params": params or {}}) + "\n")
    p.stdin.flush()
    return json.loads(p.stdout.readline())


def tool(name, **a):
    r = rpc("tools/call", {"name": name, "arguments": a})["result"]
    return r["content"][0]["text"], r.get("isError", False)


def check(name, ok, info=""):
    global fails
    print(("PASS " if ok else "FAIL ") + name, "" if ok else str(info)[:400].replace("\n", " | "))
    fails += 0 if ok else 1


rpc("initialize", {"protocolVersion": "2025-06-18"})

t, err = tool("open", url=base + "/ads.html")
check("the page opens", not err, t)
check("the ad is marked, and kept out of the row group", "[ad] Sponsored" in t and "Sponsored | Promoted Thing" not in t, t)
check("Widget A groups despite the ad coming right after it", "Widget A | $10.00" in t, t)
check("Widget B and C group too: the ad did not break the whole run", "Widget B | $20.00" in t and "Widget C | $30.00" in t, t)
check("the ad's own lines are still there, just not merged", "Promoted Thing" in t and "$1.00" in t, t)
# the ad's three lines must sit between Widget A's row and Widget B's row, in their original order
a, ad, b = t.index("Widget A | $10.00"), t.index("Sponsored"), t.index("Widget B | $20.00")
check("the ad stayed in its original place in the page", a < ad < b, t)
promoted, price = t.index("Promoted Thing"), t.index("$1.00")
check("...and its own lines kept their order", ad < promoted < price, t)

p.stdin.close()
p.wait(timeout=10)
print("ALL PASS" if not fails else "FAILED")
