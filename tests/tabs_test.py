"""Several tabs: a link or script that opens a tab is followed, state stays per tab, a tab that closes
itself or opens late is noticed, the last tab cannot be closed."""
import re, subprocess, sys, time
exe, base = sys.argv[1], sys.argv[2]
S = ["--session", "tabs"]
fails = 0
def aib(*a):
    r = subprocess.run([exe, *a, *S], capture_output=True, text=True, encoding="utf-8", timeout=120)
    return r.stdout + r.stderr
def check(name, ok, info=""):
    global fails
    print(("PASS " if ok else "FAIL ") + name, "" if ok else info[:400].replace("\n", " | "))
    fails += 0 if ok else 1
def eid(text, label):
    m = re.search(r"\[(\d+) [^\]]*" + re.escape(label), text)
    return m.group(1) if m else None
def tabs():
    return re.findall(r"^([* ]) (\d+)\. (.*)$", aib("tab", "list"), re.M)

p = aib("open", f"{base}/tabs.html")
r = aib("click", eid(p, "Blank link"))
check("target=_blank link: new tab followed and said so", "opened in a new tab: now on tab 2 of 2" in r and "opened by ?from=link" in r, r)
check("tab list shows two tabs, the new one current", len(tabs()) == 2 and tabs()[1][0] == "*", str(tabs()))

r = aib("read"); note, btn = eid(r, 'name="note"'), eid(r, "Child button")
aib("type", note, "typed in the child")
r = aib("click", btn)
check("the child tab works on its own", "child clicked" in r, r)
r = aib("tab", "switch", "1")
check("switching back shows the parent", "Tabs parent" in r or "parent" in r, r)
r = aib("click", eid(r, "Change parent"))
check("the parent tab works on its own", "parent changed" in r, r)
r = aib("tab", "switch", "2")
check("the child kept its state", "child clicked" in r and 'value="typed in the child"' in r, r)

r = aib("click", eid(r, "Close me"))
check("a tab that closes itself: back on the remaining tab, and told", "closed" in r and "parent changed" in r, r)
check("one tab left", len(tabs()) == 1, str(tabs()))
r = aib("tab", "close", "1")
check("the last tab cannot be closed", "only tab" in r, r)

r = aib("read")
r = aib("click", eid(r, "Noopener link"))
check("noopener link: new tab followed", "opened in a new tab" in r and "from=noopener" in r, r)
aib("tab", "close", "2")
r = aib("read")
r = aib("click", eid(r, "window.open button"))
check("window.open from a button: new tab followed", "opened in a new tab" in r and "from=open" in r, r)
aib("tab", "close", "2")

r = aib("read")
r = aib("click", eid(r, "Open a tab after 1.5 s"))
check("a tab that opens late is not there yet", "from=late" not in r, r)
time.sleep(2.2)
r = aib("read")
check("a tab that opened late is noticed by the next call", "from=late" in r and "opened in a new tab" in r, r)
check("two tabs now", len(tabs()) == 2, str(tabs()))
r = aib("tab", "close", "1")
r2 = aib("read")
check("closing the other tab leaves the new one current and usable", "from=late" in r2, r2)
aib("stop")
print("ALL PASS" if not fails else "FAILED")
