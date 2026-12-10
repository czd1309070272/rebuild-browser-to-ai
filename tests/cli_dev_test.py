import os, re, subprocess, sys, tempfile, time
exe, base = sys.argv[1], sys.argv[2]
ok = True
def check(name, cond, extra=""):
    global ok
    print(("PASS " if cond else "FAIL ") + name, extra if not cond else "")
    ok = ok and cond

ENV = dict(os.environ, AIB_PROFILE="temp", AIB_DAEMON_IDLE="600")
for k in ("AIB_DEV", "AIB_VISION"):
    ENV.pop(k, None)
DEV = dict(ENV, AIB_DEV="1", AIB_VISION="1", AIB_SESSION="clidev")
def aib(*a, env=DEV, stdin=None, cwd=None):
    r = subprocess.run([exe, *a], capture_output=True, text=True, encoding="utf-8", env=env, input=stdin, cwd=cwd, timeout=170)
    return r.returncode, r.stdout, r.stderr
def out(*a, **k):
    c, o, e = aib(*a, **k)
    return o + e

aib("stop", "--all")

# development commands need a session started in development mode
plain = dict(ENV, AIB_SESSION="clinodev")
c, o, e = aib("console", env=plain)
check("a dev command without AIB_DEV and no session fails early, without starting a browser", c == 1 and "AIB_DEV=1" in (o + e), o + e)
check("...and nothing is running", "no aib session" in out("status", env=plain))
c, o, e = aib("open", base + "/devpage.html", env=plain)
c, o, e = aib("console", env=plain)
check("a session started without it says how to fix that", c == 1 and "development mode is off" in e and "aib stop" in e, e)
c, o, e = aib("click", "--css", "#ok", env=plain)
check("naming an element by what it is also needs it", c == 1 and "development mode is off" in e, e)
aib("stop", env=plain)

page = out("open", base + "/devpage.html")
check("open in dev mode", "Signup" in page, page[:200])
r = out("click", "--css", "#log")
check("click by css selector", "target" in r and "Log things" in r, r[:300])
r = out("console", "--level", "error")
check("console --level error", "validation failed" in r and "careful" not in r, r[:300])
r = out("console", "--contains", "CAREFUL")
check("console --contains", "careful" in r.lower(), r[:300])
r = out("console", "--new")
r2 = out("console", "--new")
check("console --new shows only what is new", "no new" in r2.lower() or "validation failed" not in r2, r2[:300])

out("click", "--text", "Bad call")
r = out("network", "--status", "failed")
check("network --status failed", "/api/missing" in r, r[:400])
num = re.search(r"(?m)^\s*(?:!!\s*)?#?(\d+)\b[^\n]*api/missing", r)
if num:
    d = out("network", num.group(1))
    check("network <n> shows one request, secrets hidden", "SECRET123" not in d and "missing" in d, d[:400])
else:
    check("network list has numbered requests", False, r[:400])
out("click", "--css", "#quiet")
out("type", "me@x.test", "--css", "#email")
r = out("check", "--css", "#email", "--value", "me@x.test")
check("check --shows PASS", "PASS" in r and "FAIL" not in r, r[:300])
r = out("check", "--css", "#email", "--value", "nonsense")
check("check FAIL says the actual value", "FAIL" in r, r[:300])
r = out("check", "--url", "devpage", "--has-text", "Signup", "--no-text", "Exploded")
check("page checks", "FAIL" not in r and "PASS" in r, r[:300])

c, o, e = aib("click", "--css", "#nope")
check("an element that is not there is an error, exit 1", c == 1 and e.strip() != "", f"{c} {o[:100]} {e[:200]}")
r = out("type", "me@x.test", "--css", "#email")
check("type into an element named by css", "error" not in r.lower() or "me@x.test" in r, r[:300])
r = out("inspect", "--css", "#ok")
check("inspect", "verdict" in r.lower() or "clickable" in r.lower() or "box" in r.lower(), r[:300])

out("click", "--css", "#quiet")
r = out("wait-for", "--has-text", "quiet", "--timeout", "3000")
check("wait-for PASS", "PASS" in r, r[:300])
r = out("wait-for", "--has-text", "never appears", "--timeout", "700")
check("wait-for TIMEOUT says what was unmet", "TIMEOUT" in r.upper(), r[:300])
r = out("wait-for", "--text", "Quiet", "--until", "visible", "--timeout", "2000")
check("wait-for an element", "PASS" in r, r[:300])

r = out("evaluate", "document.title")
check("evaluate", "dev page" in r, r[:200])
r = out("evaluate", "-", stdin="[1,2,3].map(x => x * 2).join('-')\n")
check("evaluate - reads stdin", "2-4-6" in r, r[:200])

r = out("emulate", "--viewport", "mobile", "--color-scheme", "dark")
check("emulate", "375" in r and "dark" in r.lower(), r[:300])
r = out("emulate", "--reset")
r = out("emulate", "--geolocation", "35.6,139.7")
check("emulate --geolocation", "error" not in r.lower() or "35.6" in r, r[:300])
out("emulate", "--reset")
r = out("storage", "--kind", "local")
check("storage", r.strip() != "" and "error" not in r.lower()[:50], r[:200])
r = out("perf")
check("perf", "TTFB" in r or "ttfb" in r.lower(), r[:300])
r = out("a11y")
check("a11y", r.strip() != "", r[:200])

r = out("steps", '[{"tool":"click","target":{"css":"#ok"}},{"tool":"wait_for","has_text":"ok"},{"tool":"check","has_text":"ok"}]')
check("steps from a JSON argument", "PASS" in r and "error" not in r.lower()[:80], r[:400])
r = out("steps", "-", stdin='[{"tool":"click","target":{"css":"#quiet"}},{"tool":"check","has_text":"quiet"}]')
check("steps from stdin", "PASS" in r, r[:300])
c, o, e = aib("steps", '[{"tool":"click","target":{"css":"#quiet"}},{"tool":"check","has_text":"nonsense"}]')
check("steps stops at a failure", "FAIL" in (o + e), o + e)

# files land where the command was typed, not where the background process started
tmp = tempfile.mkdtemp(prefix="aibcli-")
r = out("export-test", "--name", "cli flow", "--save-to", "tests/flow.spec.ts", "--base-url", base, cwd=tmp)
saved = os.path.join(tmp, "tests", "flow.spec.ts")
check("export-test saves relative to the folder the command was given in", os.path.exists(saved) and "page.goto" in open(saved, encoding="utf-8").read(), r[:300])
r = out("export-test", "--save-to", "tests/flow.spec.ts", cwd=tmp)
check("...and refuses to overwrite", "already exists" in r, r[:300])
r = out("export-test", "--save-to", "tests/flow.spec.ts", "--overwrite", "--clear", cwd=tmp)
check("...unless told to", "Saved" in r, r[:300])
r = out("export-test")
check("after --clear nothing is recorded", "nothing recorded" in r, r[:200])

r = out("visual-diff", "home", "--save", cwd=tmp)
check("visual-diff --save", "error" not in r.lower()[:60], r[:300])
r = out("visual-diff", "home", cwd=tmp)
check("visual-diff compares against the baseline in that folder", "error" not in r.lower()[:60], r[:300])
check("...which was written under the command's folder", os.path.isdir(os.path.join(tmp, "aib-baselines")), os.listdir(tmp))

# ordinary commands still work in the same session, with the dev receipt
r = out("click", "--css", "#boom")
check("a page error shows up in the reply", "undefinedFunction" in r or "[dev]" in r, r[:400])
check("status mentions development mode", "development mode" in out("status"), out("status"))
out("stop", "--all")
print("ALL PASS" if ok else "FAILED"); sys.exit(0 if ok else 1)
