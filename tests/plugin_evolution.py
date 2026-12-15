"""Every command starts a fresh process. Only disposable homes and synthetic signals."""
from pathlib import Path
import os
import json
import sys
import subprocess
import tempfile

exe = sys.argv[1]
with tempfile.TemporaryDirectory() as tmp:
    home = Path(tmp)
    env = dict(os.environ, AIB_HOME=tmp)
    def cli(*args, fail=False):
        r = subprocess.run([exe, "plugin", *args], env=env, capture_output=True, encoding="utf8", timeout=60)
        assert (r.returncode!=0)==fail,(args,r.stdout,r.stderr)
        return None if fail else json.loads(r.stdout)

    def observe(name,signal="missing",task="first",*args):
        return cli("observe",name,"--site","https://fixture.test","--signal",signal,"--task-id",task,
                   "--capability","records.v1","--component","button",*args)["phase"]

    assert observe("new","repeat","a","--count","10")=="ignored"
    assert observe("new","repeat","b","--count","11")=="draft"
    assert observe("new","repeat","c","--count","12")=="draft"
    assert cli("work","new")["taskId"]=="b"
    assert observe("new","challenge")=="human"
    assert observe("new","repeat","d","--count","40")=="human"
    cli("draft","new",home/"blocked",fail=True)
    cli("review","new","--ack","other",fail=True)
    assert cli("review","new","--ack","first")["phase"]=="closed"
    assert observe("new","suspected-block")=="human"
    assert not list(home.glob("blocked"))
    assert observe("cost","slow","t","--cost-ms","100","--benefit-ms","10")=="deferred"
    assert observe("fault","fault","a")=="watch"
    assert observe("fault","fault","a")=="watch"
    assert observe("fault","login")=="ignored"
    assert observe("fault","fault","b")=="watch"
    assert observe("fault","fault","c")=="draft"
    assert cli("observe","unsupported","--site","https://fixture.test","--signal","missing","--task-id","t","--capability",
               "unknown.v1","--component","button")["phase"]=="unsupported_capability"
    assert observe("budget","missing","first","--max-tokens","5")=="draft"
    cli("draft","budget",home/"budget")
    def submit(name,folder):
        return cli("submit",name,folder,"--task-id","first","--tokens","15")["phase"]
    assert submit("budget",home/"budget")=="exhausted"
    assert cli("report","budget")==[]
    for name in ("broken","fixed"):
        assert observe(name)=="draft"
        for i in range(3):
            folder = home/(name+str(i))
            cli("draft",name,folder)
            if i==0:
                valid=(folder/"main.js").read_text(encoding="utf8")
            source = valid if name=="fixed" and i==1 else "function plan(){return []}"
            (folder/"main.js").write_text(source)
            phase=submit(name,folder)
            if name=="fixed" and i==1:
                assert phase=="ready"
                break
            assert phase==("exhausted" if i==2 else "repair")
        assert cli("work",name)["attempt"]==i+1
        assert len(cli("report",name))==i+1
        cli("draft",name,home/"extra",fail=True)
    assert not cli("discover")
    first = cli("work","fixed")["candidate"]
    cli("release","fixed",fail=True)
    cli("release","fixed","--approve-digest","bad",fail=True)
    assert cli("release","fixed","--approve-digest",first)["phase"]=="released"
    assert not cli("discover","--task","fixed","--component","button")
    assert any(r["id"]=="fixed" and r["enabled"] and r["site"]=="https://fixture.test"
               for r in cli("list","--all"))
    cli("observe","fixed","--site","https://other.test","--signal","slow","--task-id","foreign",fail=True)
    assert observe("fixed","slow","next")=="draft"
    folder=home/"upgrade"
    cli("draft","fixed",folder)
    (folder/"main.js").write_text(valid+"\n// stable revision")
    config = [dict(plugin="fixed",base=first,capability="records.v1",component="button",
                   permissions=["records.read"])]
    (home/"plugins/releases.json").write_text(json.dumps(config))
    second=cli("submit","fixed",folder,"--task-id","next","--tokens","100","--auto")
    assert second["phase"]=="released",second
    cli("regression","fixed","--digest",first,fail=True)
    assert cli("regression","fixed","--digest",second["candidate"])["phase"]=="rolled_back"
    assert cli("inspect","fixed")["version"]=="0.1.1"
    cli("enable","fixed@0.1.2",fail=True)
    assert cli("regression","fixed","--digest",first)["phase"]=="quarantined"
    assert not cli("discover")
print("ALL PASS")
