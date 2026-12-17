"""Run the same SDK boundary checks through the local daemon and loopback service."""
import json
import os
from pathlib import Path
import re
import socket
import subprocess
import sys
import tempfile
import time

exe, base = sys.argv[1:3]
with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp)
    server, client = root / "server", root / "client"
    def env(home):
        return dict(os.environ, AIB_HOME=str(home), AIB_PROFILE="temp", AIB_REMOTE="")

    def run(*args, home=client, fail=False):
        r = subprocess.run([exe, *args], env=env(home), text=True, encoding="utf8",
                           capture_output=True, timeout=30)
        assert (r.returncode != 0) == fail, (args, r.stdout, r.stderr)
        return r.stdout

    for home in (server, client):
        for name in ("filter-lines", "batch-select"):
            folder = "plugins/" + name
            digest = json.loads(run("plugin", "test", folder, home=home))["digest"]
            run("plugin", "install", folder, "--digest", digest, home=home)
            version = json.loads(Path(folder, "plugin.json").read_text(encoding="utf8"))["version"]
            run("plugin", "enable", name+"@"+version, home=home)
            run("plugin", "bind", name, "--site", base, home=home)
            run("plugin", "bind", name, "--site", base+"1", home=home, fail=True)
    assert len(json.loads(run("plugin", "capabilities"))["operations"]) >= 2
    invalid = root/"invalid"
    invalid.mkdir()
    (invalid/"main.js").write_text("function plan(){ return [] }")
    meta = json.loads(Path("plugins/filter-lines/plugin.json").read_text(encoding="utf8"))
    for change in [dict(apiVersion=2),dict(requires=["unknown.v1"]),dict(permissions=[]),
                   dict(permissions=["records.read","selection.append"])]:
        (invalid/"plugin.json").write_text(json.dumps({**meta,**change}))
        run("plugin","test",str(invalid),fail=True)
    with socket.socket() as sock:
        sock.bind(("127.0.0.1",0))
        addr = "127.0.0.1:"+str(sock.getsockname()[1])
    token = "local-only-test-token-0123456789"
    service = subprocess.Popen([exe, "serve", "--listen", addr, "--token", token], env=env(server))
    try:
        for _ in range(60):
            try:
                socket.create_connection(("127.0.0.1", int(addr.split(":")[1])), .2).close()
                break
            except OSError:
                time.sleep(.1)
        run("remote", "add", "lab", addr, token)
        for prefix, home in [([],client), (["--remote","lab"],server)]:
            page = run(*prefix, "--session", "sdk", "open", base+"/plugin-select.html")
            btn = re.search(r"\[(\d+) [^\]\n]*Collapse",page)
            assert btn, page[-500:]
            select = re.search(r"\[(\d+) select",page).group(1)
            for plugin,target,permission,term in [
                ("filter-lines",btn.group(1),"records.read","expand"),
                ("batch-select",select,"selection.read","Member2")]:
                def allow(**changes):
                    rule = dict(plugin=plugin, session="sdk", origin=base, maxRows=5, permissions=[permission])
                    rule.update(changes)
                    (home/"plugins/policy.json").write_text(json.dumps([rule]),encoding="utf8")
                rows = root / "terms.txt"
                rows.write_text(term, encoding="utf8")
                cmd = [*prefix,"--session","sdk","plugin","run",plugin,"--target",target,"--file",str(rows)]
                for overrides in [dict(session="other"),dict(origin=base+"1"),dict(permissions=[]),dict(maxRows=0)]:
                    allow(**overrides)
                    run(*cmd, fail=True)
                allow()
                result = json.loads(run(*cmd))
                assert result["matched"] == 1, result
                if plugin=="filter-lines":
                    assert result["records"] == ["Collapse / expand"]
                    matched = cmd.copy()
                    matched[matched.index(plugin):matched.index(plugin)+1] = ["--match","--task","filter lines","--component","button"]
                    assert json.loads(run(*matched))["digest"] == result["digest"]
                    matched[matched.index("button")]="canvas"
                    run(*matched,fail=True)
                    assert "Collapse / expand" not in run("plugin","history",plugin,home=home)
                run(*cmd,"--apply",fail=True)
                if plugin == "batch-select":
                    run("plugin","grant",plugin,"--preview-id",result["task"],"--task-id","wrong-target",home=home)
                    allow(permissions=[permission,"selection.append"])
                    wrong = cmd.copy()
                    wrong[wrong.index("--target")+1] = btn.group(1)
                    run(*wrong,"--apply","--task-id","wrong-target",fail=True)
            assert "Count=1 retained=true submits=0" in run(*prefix,"--session","sdk","read")
            link = ["--preview-id", result["task"]]
            if prefix:
                run(*prefix, "plugin", "grant", plugin, *link, fail=True)
            run(*cmd, "--apply", *link, fail=True)
            grant = json.loads(run("plugin", "grant", plugin, *link, home=home))
            applied = json.loads(run(*cmd, "--apply", *link))
            assert applied["task"] == grant["approvedTask"] == result["applyTaskId"]
            assert applied["added"] == 1
            assert "Count=2 retained=true submits=0" in run(*prefix,"--session","sdk","read")
            def scoped(*args):
                return json.loads(run(*prefix, "--session","sdk","plugin",*args))
            assert {m["id"] for m in scoped("discover")} == {"filter-lines","batch-select"}
            assert len(scoped("list")) == 2
            # A new origin serving the same DOM, even if policy permits it.
            other = base.replace("127.0.0.1","localhost")
            assert other != base
            run(*prefix,"--session","sdk","open",other+"/plugin-select.html")
            allow(origin=other)
            assert scoped("discover") == [] and scoped("list") == []
            run(*cmd, fail=True)
            run(*cmd, "--apply","--task-id","wrong-target",fail=True)
            run(*prefix,"--session","sdk","open",base+"/plugin-select.html")
            assert len(scoped("discover")) == 2
            run(*prefix,"--session","sdk","stop")
    finally:
        service.terminate()
        service.wait(timeout=10)
        for home in (server,client):
            subprocess.run([exe,"stop","--session","sdk"],env=env(home),capture_output=True)
        time.sleep(.5)
print("ALL PASS")
