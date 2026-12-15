"""Build a new planner from a task, reload it across processes, fix a format change in place."""
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import time

exe,base=sys.argv[1:3]
with tempfile.TemporaryDirectory() as tmp:
    root=Path(tmp)
    env=dict(os.environ,AIB_HOME=tmp,AIB_PROFILE="temp",AIB_REMOTE="")
    initial=hashlib.sha256(Path(exe).read_bytes()).digest()
    def invoke(*args):
        return subprocess.check_output([exe,*args],env=env,encoding="utf8",timeout=60)
    def plugin(*args):
        return json.loads(invoke("plugin",*args))
    def observe(signal,task):
        return plugin("observe","nav-label","--session","journey","--signal",signal,"--task-id",task,
                      "--component","button","--capability","records.v1")["phase"]
    def candidate(index,task,body):
        folder=root/str(index)
        plugin("draft","nav-label",folder)
        (folder/"main.js").write_text(body,encoding="utf8")
        return plugin("submit","nav-label",folder,"--task-id",task,"--tokens","100","--auto")
    def rules(base_hash):
        rule=dict(plugin="nav-label",permissions=["records.read"])
        (root/"plugins/releases.json").write_text(json.dumps([dict(rule,base=base_hash,
            component="button",capability="records.v1")]))
        (root/"plugins/policy.json").write_text(json.dumps([dict(rule,origin=base,session="journey",maxRows=5)]))
    terms=root/"terms"
    def match(text,task):
        terms.write_text(text,encoding="utf8")
        return plugin("run","--match","--task","nav-label","--component","button",
                      "--target",target,"--session","journey","--file",terms,"--task-id",task)
    def pid():
        return re.search(r"pid (\d+)",invoke("status")).group(1)
    try:
        page=invoke("--session","journey","open",base+"/plugin-select.html")
        target=re.search(r"\[(\d+) [^\]\n]*Collapse",page).group(1)
        original=pid()
        assert plugin("discover","--task","nav-label")==[]
        assert observe("missing","start")=="draft"
        rules("")
        v1=candidate(1,"start",'function plan({input,records}){return records.flatMap((s,i)=>input.includes("*")||input.includes(s)?[i]:[])}')
        assert v1["phase"]=="released"
        assert match("Collapse / expand","first")["records"]==["Collapse / expand"]
        assert match("Collapse / expand","second")["digest"]==v1["active"]
        for task,phase in [("fault1","watch"),("fault2","draft")]:
            assert match("Collapse/expand",task)["matched"]==0
            assert observe("fault",task)==phase
        rules(v1["active"])
        assert candidate(2,"fault2","function plan(){return []}")["phase"]=="repair"
        assert match("Collapse / expand","stable")["digest"]==v1["active"]
        v2=candidate(3,"fault2",r'''function plan({input,records}){
            const norm=s=>s.replace(/\s+/g,"");
            const keys=new Set(input.map(norm));
            return records.flatMap((s,i)=>keys.has("*")||keys.has(norm(s))?[i]:[]);
        }''')
        assert v2["phase"]=="released" and v2["active"]!=v1["active"]
        result=match("Collapse/expand","final")
        assert result["digest"]==v2["active"] and result["matched"]==1
        assert match("missing","negative")["records"]==[]
        assert "Count=1 retained=true submits=0" in invoke("--session","journey","read")
        assert pid()==original and hashlib.sha256(Path(exe).read_bytes()).digest()==initial
    finally:
        invoke("--session","journey","stop")
        time.sleep(.5)
print("ALL PASS")
