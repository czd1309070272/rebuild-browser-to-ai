# Form filling: labels, state flags, live values, pickers, custom widgets, fill, upload.
# Usage: forms_test.py <aib.exe> <http base>   (serve tests/ over http)
import json, os, re, subprocess, sys, tempfile, time
exe, base = sys.argv[1], sys.argv[2]
p = subprocess.Popen([exe, "mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8",
                     env=dict(os.environ, AIB_PROFILE="temp", AIB_DASHBOARD_PORT="off"))
n = 0
def rpc(method, params=None):
    global n; n += 1
    p.stdin.write(json.dumps({"jsonrpc": "2.0", "id": n, "method": method, "params": params or {}}) + "\n"); p.stdin.flush()
    return json.loads(p.stdout.readline())
def tool(name, **a):
    t = time.time(); r = rpc("tools/call", {"name": name, "arguments": a})["result"]
    return r["content"][0]["text"], r.get("isError", False), int((time.time() - t) * 1000)
rpc("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "0"}})
fails = []
def check(ok, what, detail=""):
    print(("PASS " if ok else "FAIL ") + what + ("" if ok else f"  <<{detail[:300]}>>"))
    if not ok: fails.append(what)
def el(txt, pattern):
    m = re.search(r"\[(\d+) " + pattern, txt)
    return int(m.group(1)) if m else None
def line(txt, id_):
    return next((l for l in txt.splitlines() if f"[{id_} " in l), "")

t, _, _ = tool("open", url=base + "/forms.html")
check("click: Full name" not in t and "Full name | [" in t, "labels are names, not click targets", t)
check(re.search(r'name="f_101" required', t) is not None, "required flag", t)
check(re.search(r'name="order"[^\]]* readonly', t) is not None, "readonly flag", t)
check(re.search(r'name="coupon"[^\]]* disabled', t) is not None, "disabled flag", t)
check(re.search(r"\[\d+ checkbox: Subscribe to newsletter checked\]", t) is not None, "ARIA checkbox with state", t)
check(re.search(r"\[\d+ switch: Dark mode\]", t) is not None, "ARIA switch (off)", t)
check(re.search(r"\[\d+ combobox: Choose a city\]", t) is not None, "custom combobox", t)
check(re.search(r'\[\d+ editable label="Rich editor"\] initial text', t) is not None, "contenteditable is an editable element", t)

name, email, country, comments = el(t, 'input text name="f_101"'), el(t, 'input email'), el(t, "select"), el(t, "textarea")
agree, pro, bday, vol, avatar = el(t, 'toggle checkbox name="agree"'), el(t, 'toggle radio name="plan"[^\\]]*\\] Free \\[\\d+'), el(t, "input date"), el(t, "input range"), el(t, "input file")
pro = int(re.search(r"Free \[(\d+) toggle radio", t).group(1))
news, dark, city, editor = el(t, "checkbox: Subscribe"), el(t, "switch: Dark"), el(t, "combobox"), el(t, "editable")
coupon, order = el(t, 'input text name="coupon"'), el(t, 'input text name="order"')

# single actions
t, err, _ = tool("select", id=country, value="Japan")
check("*Japan" in line(t, country) and "*United States" not in line(t, country), "select shows the live choice", line(t, country))
t, err, _ = tool("type", id=comments, text="Line one")
check('value="Line one"' in line(t, comments), "textarea shows its value", line(t, comments))
t, err, _ = tool("type", id=bday, text="2024-05-06")
check(not err and 'value="2024-05-06"' in line(t, bday), "date input takes YYYY-MM-DD", t[:300])
t, err, _ = tool("type", id=bday, text="May 6 2024")
check(err and "YYYY-MM-DD" in t, "bad date format is reported with the expected format", t[:200])
t, err, _ = tool("type", id=coupon, text="X")
check(err and "disabled" in t, "typing into a disabled field is refused", t[:200])
t, err, _ = tool("type", id=order, text="X")
check(err and "read-only" in t, "typing into a read-only field is refused", t[:200])
t, err, _ = tool("type", id=editor, text="Hello rich world")
check(re.search(r'editable label="Rich editor"\] Hello rich world', t) is not None and "initial text" not in t, "typing replaces editable content", line(t, editor))

# custom dropdown: options appear at the end of the page
t, err, _ = tool("click", id=city)
check("(open)" in line(t, city), "combobox shows it is open", line(t, city))
tokyo = el(t, "option: Tokyo")
check(tokyo is not None, "options of the opened dropdown are listed", t[-400:])
t, err, _ = tool("click", id=tokyo)
check(re.search(r"\[\d+ combobox: Tokyo\]", t) is not None, "choosing an option updates the combobox", t)

# fill several at once (ids are still valid: same page)
t, _, _ = tool("read")
ids = {k: el(t, pat) for k, pat in [("name", 'input text name="f_101"'), ("email", "input email"), ("country", "select"),
       ("agree", 'toggle checkbox name="agree"'), ("news", "checkbox: Subscribe"), ("dark", "switch: Dark"),
       ("vol", "input range"), ("avatar", "input file"), ("coupon", 'input text name="coupon"')]}
ids["pro"] = int(re.search(r"Free \[(\d+) toggle radio", t).group(1))
upl = os.path.join(tempfile.mkdtemp(), "photo.txt"); open(upl, "w").write("x")
t, err, ms = tool("fill", fields=[
    {"id": ids["name"], "value": "Ada Lovelace"}, {"id": ids["email"], "value": "ada@example.com"},
    {"id": ids["country"], "value": "China"}, {"id": ids["agree"], "value": True}, {"id": ids["pro"], "value": True},
    {"id": ids["news"], "value": False}, {"id": ids["dark"], "value": "on"}, {"id": ids["vol"], "value": "7"},
    {"id": ids["avatar"], "value": upl}, {"id": ids["coupon"], "value": "SAVE"}])
print(f"[fill {ms}ms]")
check('value="Ada Lovelace"' in t and 'value="ada@example.com"' in t, "fill: text fields", t)
check(re.search(r"\*China", t) is not None, "fill: select", t)
check(re.search(r'name="agree" checked', t) is not None, "fill: checkbox on", t)
check(re.search(r'name="plan" checked\] Pro', t) is not None, "fill: radio", t)
check(re.search(r"checkbox: Subscribe to newsletter\]", t) is not None, "fill: ARIA checkbox off", t)
check(re.search(r"switch: Dark mode checked\]", t) is not None, "fill: ARIA switch on", t)
check('value="7"' in line(t, ids["vol"]), "fill: range", line(t, ids["vol"]))
check("photo.txt" in line(t, ids["avatar"]), "fill: file path uploads", line(t, ids["avatar"]))
check(re.search(r"1 of 10 fields failed: \d+: element \d+ is disabled", t) is not None, "fill: the failing field is reported, others still filled", t[:300])

# fill again with the same values is idempotent for toggles
t, err, _ = tool("fill", fields=[{"id": ids["agree"], "value": True}, {"id": ids["dark"], "value": True}])
check(re.search(r'name="agree" checked', t) is not None and "Dark mode checked" in t, "toggles are not flipped back when already set", t)

# fill picks from a custom dropdown (opens it, clicks the matching option)
t, _, _ = tool("read")
cbid = el(t, "combobox")
t, err, _ = tool("fill", fields=[{"id": cbid, "value": "shanghai"}])
check(re.search(r"\[\d+ combobox: Shanghai\]", t) is not None and "(fill:" not in t, "fill: custom dropdown option (case-insensitive)", t[:400])
t, err, _ = tool("fill", fields=[{"id": el(t, "combobox"), "value": "Paris"}])
check('no option "Paris" was offered' in t, "fill: missing dropdown option is reported", t[:400])
t, err, _ = tool("fill", fields=[{"id": el(t, "combobox"), "value": "Tokyo"}])

# submit with a click
sub = el(t, "button: Submit")
t, err, _ = tool("click", id=sub)
url = next((l for l in t.splitlines() if l.startswith("http")), "")
check("f_101=Ada+Lovelace" in url and "f_103=cn" in url and "agree=on" in url and "city=Tokyo" in url, "form submits with the filled values", url)

p.stdin.close(); p.wait(timeout=20)
print("ALL PASS" if not fails else f"{len(fails)} FAIL")
sys.exit(1 if fails else 0)
