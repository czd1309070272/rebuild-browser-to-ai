"""Site memory: remember/recall/forget/forget_site. memory.html and memory2.html share a host (same
test server) but have different content, so navigating between them exercises the real case this is
for: a locator saved on one page of a site no longer matching once the site moves on."""
import json, os, re, socket, subprocess, sys, threading
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer

exe, base = sys.argv[1], sys.argv[2]


def serve_second():
    """A second server on another port of the same host (127.0.0.1), for the port-isolation
    check below: on a dev host, a different port is usually a different, unrelated project."""
    here = os.path.dirname(os.path.abspath(__file__))

    class Quiet(SimpleHTTPRequestHandler):
        def __init__(self, *a, **k):
            super().__init__(*a, directory=here, **k)

        def log_message(self, *a):
            pass

    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        port = s.getsockname()[1]
    srv = ThreadingHTTPServer(("127.0.0.1", port), Quiet)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    return srv, f"http://127.0.0.1:{port}"

p = subprocess.Popen([exe, "mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8")
n = 0
fails = 0


def rpc(method, params=None):
    global n
    n += 1
    p.stdin.write(json.dumps({"jsonrpc": "2.0", "id": n, "method": method, "params": params or {}}) + "\n")
    p.stdin.flush()
    return json.loads(p.stdout.readline())


def tool(tool_name, **a):
    r = rpc("tools/call", {"name": tool_name, "arguments": a})["result"]
    return r["content"][0]["text"], r.get("isError", False)


def check(name, ok, info=""):
    global fails
    print(("PASS " if ok else "FAIL ") + name, "" if ok else str(info)[:400].replace("\n", " | "))
    fails += 0 if ok else 1


rpc("initialize", {"protocolVersion": "2025-06-18"})

opened, _ = tool("open", url=base + "/memory.html")
check("the page opens with the button as id 1", "[1" in opened, opened)

r, err = tool("remember", name="search box", id=1, note="click this to search")
check("remember runs", not err and "search box" in r, r)

r, err = tool("recall", name="search box")
check("recall resolves the locator back to an element id", not err and "[1]" in r, r)
check("recall also returns the note", "click this to search" in r, r)

r, err = tool("recall")
check("recall with no name lists everything remembered", not err and "search box" in r and "has a locator" in r, r)

r, err = tool("remember", name="search box", note="updated note, no id this time")
check("remembering again with just a note overwrites the note", not err, r)
r, err = tool("recall", name="search box")
check("...and keeps the locator from before", "[1]" in r, r)
check("...and shows the new note, not the old one", "updated note, no id this time" in r and "click this to search" not in r, r)

r, err = tool("forget", name="search box")
check("forget deletes it", not err and "Forgot" in r, r)
r, err = tool("recall", name="search box")
check("it is really gone", "Nothing remembered" in r, r)

# miss counting and self-healing: remember on page A, then recall from page B (same host, no
# matching element) until it is dropped on its own
tool("remember", name="gone box", id=1)
tool("open", url=base + "/memory2.html")
r1, _ = tool("recall", name="gone box")
check("first miss: reported, not yet forgotten", "no longer resolves" in r1 and "Forgotten" not in r1, r1)
r2, _ = tool("recall", name="gone box")
check("second miss: still reported, still not forgotten", "no longer resolves" in r2 and "Forgotten" not in r2, r2)
r3, _ = tool("recall", name="gone box")
check("third miss: forgotten on its own", "Forgotten" in r3, r3)
r4, _ = tool("recall", name="gone box")
check("gone for good: recall now finds nothing", "Nothing remembered" in r4, r4)

# 127.0.0.1 is a dev host: a different port there is usually a different, unrelated project, so
# memory made on one port must not leak into another just because the host string matches
tool("remember", name="port probe", note="should stay on this port only")
srv2, base2 = serve_second()
tool("open", url=base2 + "/memory.html")
listing, _ = tool("recall")
check("a memory made on one localhost port does not leak into another", "port probe" not in listing, listing)
srv2.shutdown()

# a link's href disambiguates it from identical-looking siblings even after the page re-renders
# with more of them visible. Real bug, found by testing against a real page: remembering while a
# list is filtered down to a single match (its role+text alone is unique then) must still resolve
# once the list is back to showing several entries with the exact same text.
tool("open", url=base + "/memory.html")
tool("click", id=5)  # "Filter to B only": now only one "Reorder" link is on the page
filtered, _ = tool("read")
link_id = int(re.search(r"\[(\d+) Reorder\]", filtered).group(1))
tool("remember", name="reorder b", id=link_id)
tool("click", id=6)  # "Show all": three identical-text "Reorder" links exist now
r, err = tool("recall", name="reorder b")
check("a link's href still resolves it with several same-text links present", not err and "resolved" in r, r)
resolved_id = int(re.search(r"\[(\d+)\]", r).group(1))
restored, _ = tool("read")
# the compact page text does not repeat an identical href for every same-text sibling, so check by
# document order instead (the fixture always renders sku=A, B, C in that order): B is the 2nd one
ids_in_order = [int(x) for x in re.findall(r"\[(\d+) Reorder\]", restored)]
check("all 3 same-text links are back", len(ids_in_order) == 3, restored)
check("the resolved link really is sku=B (2nd of A, B, C), not just any Reorder link", ids_in_order[1:2] == [resolved_id], (resolved_id, ids_in_order))
tool("forget", name="reorder b")

tool("open", url=base + "/memory2.html")

# cap + LRU eviction: fill a host up to the cap with note-only memories, then push one more past it
for i in range(50):
    tool("remember", name=f"e{i}", note="x")
listing, _ = tool("recall")
check("exactly 50 entries fit", listing.count(": x") == 50, listing.count(": x"))
tool("remember", name="e50", note="x")
listing, _ = tool("recall")
check("one more stays capped at 50, not 51", listing.count(": x") == 50, listing.count(": x"))
check("the oldest one (e0) was evicted", '"e0"' not in listing, listing)
check("the newest one (e50) is there", '"e50"' in listing, listing)
check("a middle one touched more recently than e0 survives", '"e49"' in listing, listing)

r, err = tool("forget_site")
check("forget_site clears the whole host", not err and "Forgot everything" in r, r)
listing, _ = tool("recall")
check("...and recall confirms it is empty", "Nothing remembered" in listing, listing)

p.stdin.close()
p.wait(timeout=10)
print("ALL PASS" if not fails else "FAILED")
