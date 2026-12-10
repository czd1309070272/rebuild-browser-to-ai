"""A frozen page: the browser is replaced by one on the same page, typed values and cookies kept;
an action that names an id is not carried out on the new page. Also the evidence switch."""
import subprocess, sys, time
exe, base = sys.argv[1], sys.argv[2]
S = ["--session", "rec"]
def aib(*a):
    r = subprocess.run([exe, *a, *S], capture_output=True, text=True, encoding="utf-8")
    return (r.stdout + r.stderr)
fails = 0
def check(name, ok, info=""):
    global fails
    print(("PASS " if ok else "FAIL ") + name, "" if ok else info[:300])
    fails += 0 if ok else 1
aib("open", f"{base}/freeze.html")
aib("type", "1", "kept across the restart")
r = aib("evidence", "off"); check("evidence off", "is off" in r, r)
r = aib("evidence"); check("evidence status", "off" in r, r)
r = aib("evidence", "on"); check("evidence on", "is on" in r, r)
t = time.time(); r = aib("click", "3")
check("a frozen page is reported", "stopped responding" in r and "same page" in r, r)
r = aib("click", "2")
check("the old ids are not used on the new page", "NOT carried out" in r and "reopened" in r, r)
r = aib("read")
check("typed value is back after the restart", 'value="kept across the restart"' in r, r)
r = aib("open", f"{base}/freeze.html"); check("open works afterwards", "Freeze test" in r, r)
aib("stop")
print("ALL PASS" if not fails else "FAILED")
