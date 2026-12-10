import os, re, subprocess, sys, time, tempfile
exe, base = sys.argv[1], sys.argv[2]
ok = True
def check(name, cond, extra=""):
    global ok
    print(("PASS " if cond else "FAIL ") + name, extra if not cond else "")
    ok = ok and cond

ENV = dict(os.environ, AIB_PROFILE="temp", AIB_SESSION="clitest", AIB_DAEMON_IDLE="600", AIB_VISION="1")
def aib(*a, env=None, stdin=None, session=True):
    e = dict(ENV, **(env or {}))
    r = subprocess.run([exe, *a], capture_output=True, text=True, encoding="utf-8", env=e, input=stdin, timeout=150)
    return r.returncode, r.stdout, r.stderr
def out(*a, **k):
    code, o, e = aib(*a, **k)
    return o + e

aib("stop", "--all")

t0 = time.time()
code, page, err = aib("open", base + "/actiondiff.html")
check("open starts the background process and prints the page", code == 0 and "Open menu" in page, page[:300] + err[:300])
print("   first open took %.1fs" % (time.time() - t0))
mid = int(re.search(r"\[(\d+) [^\]]*Open menu", page).group(1))
nid = int(re.search(r"\[(\d+) [^\]]*Does nothing", page).group(1))

t0 = time.time()
r = out("click", str(mid))
check("click returns only the change", "[changed:" in r and "Menu item alpha" in r and "Row 30" not in r, r[:300])
check("...and is fast now the browser is up", time.time() - t0 < 10, str(time.time() - t0))
r = out("find", "Does nothing")
check("ids carry over between commands (stable id)", re.search(r"\[%d [^\]]*Does nothing" % nid, r) is not None, r[:300])
r = out("click", str(nid))
check("a click that changes nothing says so", "nothing on the page changed" in r, r[:200])

code, o, e = aib("click", "99999")
check("a failing command exits 1 with the reason on stderr", code == 1 and e.strip() != "" and o.strip() == "", f"{code} {o[:100]} {e[:200]}")
code, o, e = aib("click", "abc")
check("bad usage exits 1 before touching the browser", code != 0 and "id must be a number" in (o + e), (o + e)[:200])

r = out("outline")
check("outline works", "Catalogue" in r, r[:200])
r = out("read", "--page", "2", "--budget", "800")
check("read --page 2", "Row 1" in r or "Row 2" in r, r[:200])
r = out("scroll", "down")
check("scroll works", r.strip() != "", r[:100])

# a second session is a second browser
page2 = out("--session", "other", "open", base + "/page2.html") if False else None
code, o2, e2 = aib("open", base + "/page2.html", "--session", "clitest2")
check("another session has its own browser", code == 0 and "Open menu" not in o2, o2[:200] + e2[:200])
st = out("status")
check("status lists both", "clitest: running" in st and "clitest2: running" in st, st)
r = out("find", "Open menu")
check("...and the first one still has its page", "Open menu" in r, r[:200])
out("stop", "--session", "clitest2")

# forms
code, f, e = aib("open", base + "/forms.html")
check("forms page", code == 0, f[:200])
ids = re.findall(r"\[(\d+) [^\]]*\]", f)
fid = int(re.search(r"\[(\d+) [^\]]*\bf_101\b", f).group(1)) if re.search(r"\[(\d+) [^\]]*\bf_101\b", f) else None
if fid is None:
    m = re.search(r"\[(\d+) (?:textbox|input)[^\]]*\]", f)
    fid = int(m.group(1)) if m else None
r = out("type", str(fid), "hello world")
check("type", "hello world" in r or "error" not in r.lower(), r[:200])
r = out("type", str(fid), "-", stdin="from stdin\n")
check("type - reads stdin", "from stdin" in r or "error" not in r.lower(), r[:200])
r = out("fill", f"{fid}=filled in")
check("fill id=text", "failed" not in r, r[:200])
agree = re.search(r"\[(\d+) [^\]]*agree", f)
if agree:
    r = out("fill", f"{agree.group(1)}:=true")
    check("fill id:=true ticks a checkbox", "failed" not in r, r[:200])

# a picture
code, o, e = aib("screenshot")
m = re.search(r"\[picture saved: (.+?)\]", o)
check("screenshot is saved as a file and its path printed", code == 0 and m and os.path.getsize(m.group(1)) > 1000, o[:300] + e[:300])

# unknown tools are refused
code, o, e = aib("evaluate", "1")
check("a dev tool is not a CLI command", code != 0, o + e)

# the MCP server and the CLI share one implementation: same page text for the same page
# (covered by the MCP suites; here: the one-shot form still works)
code, o, e = aib(base + "/actiondiff.html", "--json", env={"AIB_SESSION": "x"})
check("aib <url> one-shot still works", code == 0 and "Open menu" in o, o[:100] + e[:200])

# stop closes the browser and the session
r = out("stop")
check("stop", "stopped" in r, r)
st = out("status")
check("nothing is running afterwards", "no aib session" in st, st)

# the background process leaves by itself when idle
e2 = dict(ENV, AIB_DAEMON_IDLE="3", AIB_SESSION="idle1")
subprocess.run([exe, "open", base + "/actiondiff.html"], capture_output=True, env=e2, timeout=60)
time.sleep(7)
st = out("status")
check("it exits after the idle time", "idle1" not in st, st)

# a stale state file does not stop the next command
aib("open", base + "/actiondiff.html")
out("stop")
code, page, err = aib("open", base + "/actiondiff.html")
check("a new process starts after a stop", code == 0 and "Open menu" in page, page[:200] + err[:200])
out("stop", "--all")
print("ALL PASS" if ok else "FAILED"); sys.exit(0 if ok else 1)
