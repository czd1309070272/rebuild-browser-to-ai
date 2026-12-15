"""Untrusted plugin files cannot replace the offline oracle or promote a slow version."""
from pathlib import Path
import json
import os
import shutil
import subprocess
import sys
import tempfile

exe = sys.argv[1]
with tempfile.TemporaryDirectory() as tmp:
    pkg = Path(tmp)/"fixture"
    shutil.copytree("plugins/filter-lines",pkg)
    env = dict(os.environ,AIB_HOME=tmp)

    def cli(*args,fail=False):
        r = subprocess.run([exe,"plugin",*args],env=env,capture_output=True,encoding="utf8",timeout=60)
        assert (r.returncode != 0)==fail,(args,r.stderr,r.stdout)
        return None if fail else json.loads(r.stdout)

    base = cli("test",pkg)["digest"]
    cli("install",pkg,"--digest",base)
    cli("enable","filter-lines@0.1.0")
    original = (pkg/"main.js").read_text()
    manifest = json.loads((pkg/"plugin.json").read_text(encoding="utf8"))
    (pkg/"report.json").write_text('{"pass":true}')
    for number,source,reason in [
        (1,"function plan(){return [0,1]}","replay"),
        (2,original.replace("return records","const end=Date.now()+85;while(Date.now()<end){} return records"),"regression"),
        (3,original+"\n// reviewed candidate","")]:
        version = f"0.1.{number}"
        manifest["version"]=version
        (pkg/"plugin.json").write_text(json.dumps(manifest))
        (pkg/"main.js").write_text(source)
        cli("promote",pkg,"--base",base,"--reason","offline comparison",fail=bool(reason))
        report = cli("report","filter-lines@"+version)[-1]
        d=report["detail"]
        assert d["candidate"]==report["digest"] and d["base"]==base
        assert d["pass"]== (not reason),d
        if reason:
            assert reason in d["error"],d
            cli("install",pkg,"--digest",report["digest"],fail=True)
            assert cli("inspect","filter-lines")["version"]=="0.1.0"
        else:
            assert d["benchmark"]["candidate"]["samples"]==20
            assert cli("inspect","filter-lines")["version"]==version
print("ALL PASS")
