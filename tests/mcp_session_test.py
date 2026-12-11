"""An `aib mcp` session registers itself next to CLI ones, so `aib status` and the launcher see
it and can stop its browser; the MCP connection itself survives a stop and cleans up on exit."""
import json, os, subprocess, sys, tempfile, time

exe, base = sys.argv[1], sys.argv[2]
fails = 0


def check(name, ok, info=""):
    global fails
    print(("PASS " if ok else "FAIL ") + name, "" if ok else str(info)[:400].replace("\n", " | "))
    fails += 0 if ok else 1


home = tempfile.mkdtemp()
env = dict(os.environ, AIB_HOME=home, AIB_PROFILE="temp")
env.pop("AIB_EVIDENCE", None)


def aib(*a, timeout=20):
    r = subprocess.run([exe, *a], capture_output=True, text=True, encoding="utf-8", errors="replace", env=env, timeout=timeout)
    return r.returncode, (r.stdout + r.stderr).strip()


p = subprocess.Popen([exe, "mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, encoding="utf-8", env=env)
try:
    def rpc(i, method, params=None):
        p.stdin.write(json.dumps({"jsonrpc": "2.0", "id": i, "method": method, "params": params or {}}) + "\n")
        p.stdin.flush()
        return json.loads(p.stdout.readline())

    rpc(1, "initialize", {"protocolVersion": "2025-06-18"})
    end = time.time() + 10
    out = ""
    while time.time() < end:
        code, out = aib("status")
        if ": running (" in out:
            break
        time.sleep(0.2)
    check("the mcp session shows up in `aib status`", ": running (" in out and "via mcp" in out, out)

    code, out = aib("status")
    name = next((l.split(":")[0] for l in out.splitlines() if ": running (" in l), None)
    check("found its name in `aib status`", name is not None, out)
    code, out = aib("evidence", "off", "--session", name)
    check("a generic `call` (the launcher's evidence switch) reaches it", code == 0 and "evidence" in out, out)
    code, out = aib("evidence", "status", "--session", name)
    check("...and the change stuck", "off" in out, out)

    code, out = aib("stop", "--all")
    check("stop reaches it", "stopped" in out, out)

    r = rpc(2, "tools/list")
    check("the mcp connection still answers after stop", "result" in r and any(t["name"] == "open" for t in r["result"]["tools"]), r)

    code, out = aib("status")
    check("it is still listed (only its browser closed, not the connection)", ": running (" in out and "via mcp" in out, out)

    p.stdin.close()
    p.wait(timeout=10)

    code, out = aib("status")
    check("its entry is gone once the mcp connection itself ends", "no aib session is running" in out, out)
finally:
    if p.poll() is None:
        p.kill()

print("ALL PASS" if not fails else "FAILED")
