"""`extract`: a <table> read as rows and columns. Fixture built from what real pages actually do
(a spacer <tr> with no cells, a colspan row, a rowspan row, several tables on one page) - these
cases came from testing against real sites (Wikipedia tables), not invented for the fixture."""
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

opened, _ = tool("open", url=base + "/extract.html")
check("both tables are marked, the plain div is not", "[1 table:" in opened and "[2 table:" in opened and "Ginny" not in opened.split("[2 table:")[0].split("Rank")[0], opened)

t1, err1 = tool("extract", id=1)
check("extract runs", not err1, t1)
check("the empty spacer <tr> is dropped, not shown as 0 columns", "3 data row(s)" in t1 and "0 of 3" not in t1, t1)
check("a normal row", "Alice | 91 | top" in t1, t1)
check("an empty cell is kept as a column, not flagged short", "Bob | 77 |" in t1 and "Bob | 77 |  [only" not in t1, t1)
check("a colspan row is flagged short, not silently misaligned", "Carol (disqualified) | dq  [only 2 of 3 columns]" in t1, t1)

t2, err2 = tool("extract", id=2)
check("second table on the same page", not err2 and "Rank | Who | Points" in t2, t2)
check("a rowspan row is flagged short", "Erin | 10  [only 2 of 3 columns]" in t2, t2)
check("the row after a rowspan has its own first cell and is not flagged", "3 | Fay | 5" in t2 and "3 | Fay | 5  [only" not in t2, t2)

_, err3 = tool("extract", id=999)
check("an id that is not a table is an error, not a crash", err3)

p.stdin.close()
p.wait(timeout=10)
print("ALL PASS" if not fails else "FAILED")
