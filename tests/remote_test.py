"""Controlling another computer's browsers: `aib serve` (the small server), `aib remote`, `--remote`,
`aib mcp --remote`. The "other computer" is a second AIB_HOME on this one, reached over loopback."""
import threading, re
import json, os, socket, subprocess, sys, tempfile, time
from concurrent.futures import ThreadPoolExecutor

exe, base = sys.argv[1], sys.argv[2]
fails = 0


def check(name, ok, info=""):
    global fails
    print(("PASS " if ok else "FAIL ") + name, "" if ok else str(info)[:400].replace("\n", " | "))
    fails += 0 if ok else 1


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def wait_port(port, secs=15):
    end = time.time() + secs
    while time.time() < end:
        try:
            socket.create_connection(("127.0.0.1", port), 1).close()
            return True
        except OSError:
            time.sleep(0.2)
    return False


srv_home, cli_home = tempfile.mkdtemp(), tempfile.mkdtemp()
env_srv = dict(os.environ, AIB_HOME=srv_home, AIB_PROFILE="temp", AIB_DAEMON_IDLE="300")
env_srv.pop("AIB_EVIDENCE", None)
env_srv.pop("AIB_REMOTE", None)
env_cli = dict(os.environ, AIB_HOME=cli_home, AIB_PROFILE="temp")
env_cli.pop("AIB_REMOTE", None)


def aib(*a, env=None, timeout=150):
    r = subprocess.run([exe, *a], capture_output=True, text=True, encoding="utf-8", errors="replace", env=env or env_cli, timeout=timeout)
    return r.returncode, r.stdout + r.stderr


def raw(port, msg):
    s = socket.create_connection(("127.0.0.1", port), 5)
    s.sendall(((msg if isinstance(msg, str) else json.dumps(msg)) + "\n").encode())
    s.settimeout(10)
    data = b""
    try:
        while not data.endswith(b"\n"):
            chunk = s.recv(4096)
            if not chunk:
                break
            data += chunk
    except OSError:
        pass
    s.close()
    return data.decode(errors="replace")


port, port2 = free_port(), free_port()
TOKEN = "t0ken-for-the-test-0123456789"
srv = subprocess.Popen([exe, "serve", "--listen", f"127.0.0.1:{port}", "--token", TOKEN], env=env_srv, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
srv2 = None
try:
    check("the server listens", wait_port(port))
    code, out = aib("remote", "list")
    check("no computers to begin with", "no computers yet" in out, out)
    code, out = aib("remote", "add", "pc2", f"127.0.0.1:{port}", TOKEN)
    check("remote add reaches the server and says so", "added" in out and "aib server" in out, out)
    code, out = aib("remote", "ping", "pc2")
    check("remote ping", code == 0 and "aib server" in out and " ms" in out, out)
    def audit_rows():
        with open(os.path.join(cli_home, "audit.jsonl"), encoding="utf8") as f:
            return [json.loads(line) for line in f]
    before = len(audit_rows())
    with ThreadPoolExecutor(6) as pool:
        replies = list(pool.map(lambda _: aib("remote", "ping", "pc2"), range(12)))
    check("parallel pings have intact audit records", all(code == 0 for code, _ in replies)
          and len(audit_rows()) == before + 12)
    code, out = aib("remote", "__read", "pc2", '{"op":"stop_all"}')
    check("launcher reads cannot send actions", code != 0 and "unsupported read" in out, out)
    code, out = aib("remote", "__read", "pc2", '{"op":"memory_list"}')
    check("launcher reads use CLI transport", code == 0 and json.loads(out)["ok"], out)
    code, out = aib("remote", "tunnel", "pc2", exe, "-bad", exe, "wan")
    check("reject SSH options in place of aliases", code != 0, out)
    registry = os.path.join(cli_home, "remotes.json")
    with open(registry, encoding="utf8") as f:
        saved = json.load(f)
    peer = dict(config=os.path.abspath(exe), alias="example")
    saved["pc2"]["tunnel"] = dict(lan=peer, wan=peer, port=port, paused=True, generation="test")
    with open(registry, "w", encoding="utf8") as f:
        json.dump(saved, f)
    for args in [("remote","ping","pc2"), ("--remote","pc2","status"), ("remote","__read","pc2",'{"op":"memory_list"}')]:
        code, out = aib(*args)
        check("pause never falls back to live plain TCP: " + args[-1], code != 0 and "暂停" in out, out)
    code, out = aib("remote","tunnel","pc2","off")
    code, out = aib("remote","ping","pc2")
    check("detaching restores original endpoint", code == 0 and "aib server" in out, out)
    code, out = aib("remote", "add", "bad", f"127.0.0.1:{port}", "not-the-token")
    check("a wrong token is refused", "wrong token" in out, out)
    aib("remote", "remove", "bad")

    for home_env in (env_cli, env_srv):
        code, out = aib("plugin", "test", "plugins/batch-select", env=home_env)
        assert code == 0, out
        digest = json.loads(out)["digest"]
        assert aib("plugin", "install", "plugins/batch-select", "--digest", digest, env=home_env)[0] == 0
        assert aib("plugin","bind","batch-select","--site",base,env=home_env)[0] == 0
        version = json.loads(aib("plugin", "list", "--all", env=home_env)[1])[0]["version"]
        assert aib("plugin", "enable", "batch-select@" + version, env=home_env)[0] == 0
    code, out = aib("--remote", "pc2", "open", f"{base}/plugin-select.html", "--session", "rt")
    names = os.path.join(cli_home, "rows.txt")
    with open(names, "w") as file:
        file.write("Member1\nMember2")
    run = ["--remote", "pc2", "--session", "rt", "plugin", "run", "batch-select",
           "--target", "1", "--file", names]
    assert aib(*run, "--preview")[0] != 0
    with open(os.path.join(srv_home, "plugins", "policy.json"), "w") as f:
        json.dump([dict(plugin="batch-select", session="rt", origin=base, maxRows=200,
                        permissions=["selection.read", "selection.append"])], f)

    # A default-page approval must never authorize another task in this browser.
    lane = ["--lane", "staff"]
    assert aib("--remote", "pc2", "--session", "rt", "open", base+"/plugin-select.html", *lane)[0] == 0
    code, out = aib(*run, *lane, "--preview", "--task-id", "lane-deny")
    check("named page cannot inherit primary plugin policy", code != 0 and "policy denied" in out, out)
    with open(os.path.join(srv_home, "plugins", "policy.json"), "w") as f:
        json.dump([dict(plugin="batch-select", session=s, origin=base, maxRows=200,
                        permissions=["selection.read", "selection.append"]) for s in ("rt", "rt@staff")], f)
    code, out = aib(*run, *lane, "--preview", "--task-id", "lane-preview")
    check("plugin preview in explicitly authorized lane", code == 0, out)
    assert aib("plugin", "grant", "batch-select", "--preview-id", "lane-preview", "--task-id", "lane-grant", env=env_srv)[0] == 0
    code, out = aib(*run, "--apply", "--task-id", "lane-grant")
    check("lane grant rejected on primary page", code != 0, out)
    assert aib("--remote", "pc2", "--session", "rt", "stop", *lane)[0] == 0

    def approve(task):
        code, out = aib(*run, "--preview", "--task-id", task+"-preview")
        assert code == 0, out
        args = ["plugin", "grant", "batch-select", "--preview-id", task+"-preview", "--task-id", task]
        assert aib("--remote", "pc2", *args)[0] != 0
        code, out = aib(*args, env=env_srv)
        assert code == 0, out

    approve("remote-trial")
    code, out = aib(*run, "--apply", "--task-id", "remote-trial")
    check("run approved plugin on remote", code == 0 and '"added":2' in out, out)
    code, out = aib("--remote", "pc2", "plugin", "status", "batch-select", "--task-id", "remote-trial")
    check("retrieve remote receipt", code == 0 and "run.end" in out and digest in out, out)
    def discard(task, rows, target=1):
        request = dict(token=TOKEN, session="rt", op="plugin", id="batch-select", digest=digest,
                       task=task, apply=True, rows=rows, target=target)
        with socket.create_connection(("127.0.0.1", port), 5) as sock:
            sock.sendall((json.dumps(request) + "\n").encode())

    def wait_phase(task, phase):
        end = time.monotonic() + 10
        while time.monotonic() < end:
            reply = json.loads(raw(port, dict(token=TOKEN, op="plugin_task", session="rt",
                                              id="batch-select", task=task)))
            if reply.get("result", {}).get("op") == phase:
                return reply["result"]
            time.sleep(0.01)
        raise AssertionError((task, phase, reply))

    with open(names, "w") as file:
        file.write("Member3")
    approve("lost")
    discard("lost", ["Member3"])
    assert wait_phase("lost", "run.end")["detail"]["summary"]["added"] == 1
    code, out = aib(*run, "--apply", "--task-id", "lost")
    check("replay refused after disconnect", code != 0 and "duplicate task" in out, out)
    events = json.loads(aib("plugin", "audit", "batch-select", "--task", "lost", env=env_srv)[1])
    assert [e["op"] for e in events] == ["run.start", "batch", "run.end"]
    assert "Count=4 retained=true submits=0" in aib("--remote", "pc2", "--session", "rt", "read")[1]

    # A real long-running selection gives us a cancellation window after batch one.
    page = aib("--remote", "pc2", "--session", "rt", "open", base+"/plugin-cascader.html?slow")[1]
    target = re.search(r"\[(\d+) input", page).group(1)
    run[run.index("--target")+1] = target
    assert aib("--remote", "pc2", "--session", "rt", "type", target, "Team")[0] == 0
    rows = [f"Team / {i}" for i in range(20)]
    with open(names, "w") as file:
        file.write("\n".join(rows))
    approve("interrupt")
    discard("interrupt", rows, int(target))
    wait_phase("interrupt", "batch")
    code, out = aib("--remote", "pc2", "plugin", "cancel", "batch-select", "--task-id", "interrupt")
    assert code == 0 and json.loads(out)["cancel_requested"], out
    wait_phase("interrupt", "run.review")
    events = json.loads(aib("plugin", "audit", "batch-select", "--task", "interrupt", env=env_srv)[1])
    assert 0 < sum(e["op"] == "batch" for e in events) < len(rows)
    cancel_at = next(i for i, e in enumerate(events) if e["op"] == "cancel")
    assert [e["op"] for e in events[cancel_at + 1:] if e["op"].startswith("run.")] == ["run.review"]

    other = base.replace("127.0.0.1","localhost")
    assert other != base
    assert aib("--remote","pc2","--session","rt","open",other+"/plugin-select.html")[0] == 0
    with open(os.path.join(srv_home,"plugins","policy.json"),"w") as f:
        json.dump([dict(plugin="batch-select",session="rt",origin=other,maxRows=200,
                        permissions=["selection.read","selection.append"])],f)
    forged = dict(token=TOKEN,session="rt",op="plugin",id="batch-select",digest=digest,
                  target=1,task="cross-site",apply=False,rows=["Member1"],origin=base)
    denied = json.loads(raw(port,forged))
    assert not denied["ok"] and "unavailable on this site" in denied["text"],denied

    aib("--remote", "pc2", "stop", "--session", "rt")

    with socket.socket() as stub:
        stub.bind(("127.0.0.1", 0))
        stub.listen()
        stub.settimeout(10)

        def mismatch():
            for key in ("hello", "catalog", "task", "catalog", "digest"):
                conn, _ = stub.accept()
                with conn:
                    msg = json.loads(conn.makefile("rb").readline())
                    if key == "catalog":
                        assert msg["op"] == "plugin_catalog"
                        result = dict(origin=base,items=[dict(id="batch-select",digest=digest,site=base)])
                        conn.sendall((json.dumps(dict(ok=True,result=result))+"\n").encode())
                        continue
                    receipt = dict(task=msg.get("task"), digest=msg.get("digest"))
                    receipt[key] = "wrong"
                    conn.sendall((json.dumps(dict(ok=True, text="stub", result=receipt))+"\n").encode())

        server = threading.Thread(target=mismatch, daemon=True)
        server.start()
        assert aib("remote", "add", "stub", f"127.0.0.1:{stub.getsockname()[1]}", TOKEN)[0] == 0
        for key in ("task", "digest"):
            code, out = aib("--remote", "stub", *run[2:], "--preview", "--task-id", key)
            check("reject wrong receipt " + key, code != 0 and "unexpected receipt" in out, out)
        server.join(2)
        aib("remote", "remove", "stub")

    code, out = aib("--remote", "pc2", "open", f"{base}/forms.html", "--session", "rt")
    check("open on the other computer", code == 0 and "Form test" in out, out)
    for key in ("one", "two", "three"):
        code, out = aib("--remote", "pc2", "open", base+"/forms.html", "--session", "rt", "--lane", key)
        check("remote lane " + key, not code and "Form test" in out, out)
        assert aib("--remote", "pc2", "type", "2", key, "--session", "rt", "--lane", key)[0] == 0
    for key in ("one", "two", "three"):
        code, out = aib("--remote", "pc2", "read", "--session", "rt", "--lane", key)
        check("remote isolation " + key, not code and f'value="{key}"' in out, out)
        assert aib("--remote", "pc2", "stop", "--session", "rt", "--lane", key)[0] == 0
    check("remote lane audit records", {r["args"]["lane"] for r in audit_rows()
          if r["op"] == "lane_call" and r["tool"] == "type" and r["args"]["session"] == "rt"} == {"one", "two", "three"})
    # id 1 is the layout table (tables are now tagged for `extract`); id 2 is the first field
    code, out = aib("--remote", "pc2", "type", "2", "hello remote", "--session", "rt")
    check("type on the other computer", 'value="hello remote"' in out, out)
    code, out = aib("--remote", "pc2", "status")
    check("remote status lists its sessions", "rt: running" in out, out)
    code, out = aib("status", env=dict(env_cli, AIB_REMOTE="pc2"))
    check("AIB_REMOTE selects the remote session", code == 0 and "rt: running" in out, out)
    code, out = aib("--remote", "pc2", "status", env=dict(env_cli, AIB_REMOTE="missing"))
    check("explicit remote overrides AIB_REMOTE", code == 0 and "rt: running" in out, out)
    code, out = aib("status")
    check("this computer has no session of its own", "no aib session is running" in out, out)
    check("the session lives in the server's home", os.path.exists(os.path.join(srv_home, "daemon", "rt.json")) and not os.path.exists(os.path.join(cli_home, "daemon", "rt.json")))
    code, out = aib("--remote", "pc2", "console", "--session", "rt")
    check("development commands stay off there", code != 0 and "development" in out.lower(), out)
    code, out = aib("--remote", "pc2", "evidence", "off", "--session", "rt")
    check("other tools work too", code == 0 and "evidence" in out, out)

    # not an `aib` client: the door itself
    check("a request without the token is refused", "wrong token" in raw(port, {"op": "hello"}))
    check("a session name that is a path is refused", "session name" in raw(port, {"token": TOKEN, "op": "hello", "session": "../x"}))
    check("an unknown request is refused", "unknown request" in raw(port, {"token": TOKEN, "op": "format-c", "session": "x"}))
    check("garbage is not a request", "not a request" in raw(port, "garbage"))

    # the evidence trail of that computer can be read from here (and nothing else)
    ev = json.loads(raw(port, {"token": TOKEN, "op": "evidence_runs", "session": "x"}))
    check("the evidence runs are listed", ev.get("ok") and len(ev.get("runs", [])) >= 1, ev)
    run = ev["runs"][0]["run"]
    st = json.loads(raw(port, {"token": TOKEN, "op": "evidence_steps", "run": run, "session": "x"}))
    steps = [json.loads(l) for l in st.get("text", "").splitlines() if l.strip()]
    check("a run's steps are readable", steps and steps[0].get("tool"), st)
    shot = next((x["shot"] for x in steps if x.get("shot")), None)
    img = json.loads(raw(port, {"token": TOKEN, "op": "evidence_shot", "run": run, "file": shot, "session": "x"})) if shot else {}
    check("a screenshot comes back", img.get("ok") and len(img.get("data", "")) > 200, str(img)[:100])
    check("a path is not a run name", not json.loads(raw(port, {"token": TOKEN, "op": "evidence_steps", "run": "..", "session": "x"}))["ok"])
    check("a path is not a screenshot name", not json.loads(raw(port, {"token": TOKEN, "op": "evidence_shot", "run": run, "file": "../../log.jsonl", "session": "x"}))["ok"])
    check("evidence needs the token", "wrong token" in raw(port, {"op": "evidence_runs"}))

    # the same tools through MCP
    p = subprocess.Popen([exe, "mcp", "--remote", "pc2"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8", env=dict(env_cli, AIB_REMOTE="missing"))

    def rpc(i, method, params=None):
        p.stdin.write(json.dumps({"jsonrpc": "2.0", "id": i, "method": method, "params": params or {}}) + "\n")
        p.stdin.flush()
        return json.loads(p.stdout.readline())

    rpc(1, "initialize", {"protocolVersion": "2025-06-18"})
    tools = rpc(2, "tools/list")["result"]["tools"]
    check("mcp lists the tools", any(t["name"] == "open" for t in tools), [t["name"] for t in tools][:5])
    r = rpc(3, "tools/call", {"name": "open", "arguments": {"url": f"{base}/forms.html"}})["result"]
    text = r["content"][0]["text"]
    check("mcp open runs on the other computer", "Form test" in text and not r.get("isError"), text)
    p.stdin.close()
    p.wait(timeout=10)

    code, out = aib("--remote", "pc2", "stop", "--session", "rt")
    check("stop a remote session", "stopped" in out, out)
    code, out = aib("--remote", "pc2", "stop", "--all")
    code, out = aib("--remote", "pc2", "status")
    check("nothing is left running there", "no aib session is running" in out, out)

    # an allow list that does not include this computer: the connection is dropped
    srv2 = subprocess.Popen([exe, "serve", "--listen", f"127.0.0.1:{port2}", "--token", TOKEN, "--allow", "10.9.0.0/16"], env=dict(env_srv, AIB_HOME=tempfile.mkdtemp()), stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    check("the second server listens", wait_port(port2))
    code, out = aib("remote", "add", "walled", f"127.0.0.1:{port2}", TOKEN)
    check("an address outside --allow gets no answer", "did not answer" in out or "closed" in out, out)

    code, out = aib("remote", "remove", "pc2")
    code, out = aib("--remote", "pc2", "status")
    check("an unknown computer name says how to add one", code != 0 and "aib remote add" in out, out)
finally:
    for pr in (srv, srv2):
        if pr:
            pr.kill()
            pr.wait(timeout=10)
    # The server daemon uses its own temporary home, outside run_all's registry.
    # Also release the browser profile when a cancellation assertion fails.
    aib("stop", "--all", env=env_srv)

print("ALL PASS" if not fails else "FAILED")
