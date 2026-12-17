"""Plugin lifecycle and isolation. Only the test home is touched."""
import json
import os
import re
import time
from pathlib import Path
import subprocess
import sqlite3
import sys
import tempfile

exe, base = sys.argv[1:3]


def cli(*args, fail=False):
    r = subprocess.run([exe, "plugin", *args], cwd=root, env=env, timeout=15,
                       capture_output=True, text=True, encoding="utf-8")
    assert (r.returncode != 0) == fail, (args, r.stderr, r.stdout)
    if not fail:
        return json.loads(r.stdout)


with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp)
    env = dict(os.environ, AIB_HOME=str(root / "home"))
    speed = root / "home" / "speed.json"
    speed.parent.mkdir()
    speed.write_text('{"perSecond":0}')
    payload = ["function plan({input}){return [input[0].length]}", {"input":["a\u2028b\u2029c"]}]
    output = subprocess.check_output([exe, "__plugin_worker"], env=env,
                                     input=json.dumps(payload, ensure_ascii=False).encode())
    assert json.loads(output) == [5]
    cli("init", "sample")
    source = root / "sample" / "main.js"
    original = source.read_text(encoding="utf8")
    manifest = root / "sample" / "plugin.json"
    meta = json.loads(manifest.read_text(encoding="utf8"))
    meta["version"] = "0.1.0"
    manifest.write_text(json.dumps(meta), encoding="utf8")
    first = cli("test", "sample")["digest"]
    cli("install", "sample", "--digest", "wrong", fail=True)
    cli("install", "sample", "--digest", first)
    assert cli("discover") == []
    cli("enable", "sample@0.1.0")
    assert not cli("discover")
    def page(*args):
        return subprocess.check_output([exe, "--session", "batch", *args], env=env, encoding="utf8")

    names = root / "members.txt"
    names.write_text("\n".join(f"Member{i}" for i in range(1, 201)) +
                     "\nMember1\nDuplicate\nBlocked\nUnknown", encoding="utf8")
    try:
        text = page("open", base + "/plugin-select.html")
        assert not cli("discover","--session","batch")
        cli("bind","sample","--site",base)
        assert cli("discover","--session","batch","--component","cascader")[0]["id"] == "sample"
        assert not cli("discover","--session","batch","--component","canvas")
        target = re.search(r"\[(\d+) select", text).group(1)
        cmd = ["run", "sample", "--target", target, "--session", "batch", "--file", str(names)]
        policy = root / "home" / "plugins" / "policy.json"
        def allow(**changes):
            rule = dict(plugin="sample", session="batch", origin=base, maxRows=204,
                        permissions=["selection.read", "selection.append"])
            rule.update(changes)
            policy.write_text(json.dumps([rule]), encoding="utf8")

        def grant(preview, task):
            cli("grant", "sample", "--preview-id", preview["task"], "--task-id", task)

        cli(*cmd, "--preview", fail=True)
        for change in [dict(session="other"), dict(origin=base+"2"), dict(maxRows=203),
                       dict(permissions=["selection.append"])]:
            allow(**change)
            cli(*cmd, "--preview", fail=True)
        allow(permissions=["selection.read"])
        preview = cli(*cmd, "--preview")
        cli(*cmd, "--apply", "--task-id", "unapproved", fail=True)
        grant(preview, "readonly")
        cli(*cmd, "--apply", "--task-id", "readonly", fail=True)
        allow()
        grant(preview, "wrong-rows")
        original_names = names.read_bytes()
        names.write_text("Member2", encoding="utf8")
        cli(*cmd, "--apply", "--task-id", "wrong-rows", fail=True)
        names.write_bytes(original_names)
        grant(preview, "T1")
        assert preview["matched"] == 200 and preview["added"] == 0
        assert "Count=1 retained=true submits=0" in page("read")
        begin = time.monotonic()
        result = cli(*cmd, "--apply", "--task-id", "T1")
        print("batch elapsed", time.monotonic() - begin)
        assert result["added"] == 200 and len(result["skipped"]) == 4, result
        assert "Count=201 retained=true submits=0" in page("read")
        cli(*cmd, "--apply", "--task-id", "T1", fail=True)
        grant(cli(*cmd, "--preview"), "T2")
        assert cli(*cmd, "--apply", "--task-id", "T2")["added"] == 0
        assert cli("audit", "sample", "--task", "T1")[-1]["digest"] == first
        text = page("open", base + "/plugin-cascader.html")
        target = re.search(r"\[(\d+) input", text).group(1)
        page("type", target, "Team")
        names.write_text("Team / One\nTeam / Two\nTeam / Three", encoding="utf8")
        cmd[3] = target
        speed.write_text('{"perSecond":2}')
        pending = cli(*cmd, "--preview")
        link = ["--preview-id", pending["task"]]
        cli(*cmd, "--apply", *link, fail=True)
        cli(*cmd, "--preview", *link, fail=True)
        cli(*cmd, "--apply", *link, "--task-id", "T3", fail=True)
        cli("grant", "sample", "--preview-id", preview["task"],
            "--task-id", pending["applyTaskId"], fail=True)
        approved = cli("grant", "sample", *link)
        assert approved["approvedTask"] == pending["applyTaskId"]
        cli("grant", "sample", *link, fail=True)
        started = time.monotonic()
        result = cli(*cmd, "--apply", *link)
        assert result["task"] == pending["applyTaskId"]
        assert result["added"] == 3, result
        assert time.monotonic() - started >= 1
        cli(*cmd, "--apply", *link, fail=True)
        events = cli("audit", "sample", "--task", pending["applyTaskId"])
        assert [e["detail"]["verified"] for e in events if e["op"] == "batch"] == [1, 2, 3]
        speed.write_text('{"perSecond":0}')
        for mode in ["transient", "lost", "duplicate", "ambiguous", "tags", "late", "drift"]:
            success = mode in ("transient", "late")
            text = page("open", base + "/plugin-cascader.html?" + mode)
            cmd[3] = re.search(r"\[(\d+) input", text).group(1)
            page("type", cmd[3], "Team")
            grant(cli(*cmd, "--preview"), mode)
            cli(*cmd, "--apply", "--task-id", mode, fail=not success)
            last = cli("status", "sample", "--task-id", mode)
            assert last["op"] == ("run.end" if success else "run.review")
            if mode == "lost":
                assert "Team / Two" not in page("read")
            if mode == "drift":
                assert "UnexpectedClick" not in page("read")
        allow(maxRows=263)
        text = page("open", base + "/plugin-cascader.html?bulk")
        cmd[3] = re.search(r"\[(\d+) input", text).group(1)
        page("type", cmd[3], "Team")
        names.write_text("\n".join(f"Team / {i}" for i in range(263)), encoding="utf8")
        speed.write_text('{"perSecond":2}')
        grant(cli(*cmd, "--preview"), "overbudget")
        cli(*cmd, "--apply", "--task-id", "overbudget", fail=True)
        assert not any(e["op"] == "batch" for e in cli("audit", "sample", "--task", "overbudget"))
        speed.write_text('{"perSecond":0}')
        grant(cli(*cmd, "--preview"), "bulk")
        result = cli(*cmd, "--apply", "--task-id", "bulk")
        assert result["added"] == result["selected"] == 263 and not result["skipped"]
        events = cli("audit", "sample", "--task", "bulk")
        counts = [0] + [e["detail"]["verified"] for e in events if e["op"] == "batch"]
        assert counts[-1] == 263 and len(counts) < 264
        assert all(1 <= b - a <= 8 for a, b in zip(counts, counts[1:]))
    finally:
        page("stop")
        time.sleep(0.5)
    cli("pin", "sample")
    for version, src in [("0.2.0", "function plan(){return process.env}"),
                         ("0.2.1", "function plan(){while(true){}}"),
                         ("0.2.2", "function plan(x){return x.input.map(()=>1)}")]:
        source.write_text(src, encoding="utf8")
        meta["version"] = version
        manifest.write_text(json.dumps(meta), encoding="utf8")
        cli("test", "sample", fail=True)
        assert cli("report", "sample@" + version)[0]["detail"]["pass"] is False
    meta["version"] = "0.3.0"
    manifest.write_text(json.dumps(meta), encoding="utf8")
    source.write_text(original, encoding="utf8")
    new = cli("test", "sample", "--parent", "0.2.2")["digest"]
    cli("install", "sample", "--digest", new)
    cli("enable", "sample@0.3.0", fail=True)
    cli("unpin", "sample")
    cli("enable", "sample@0.3.0")
    assert cli("rollback", "sample", "--to", "0.1.0")["after"] == first
    assert cli("history", "sample")[-1]["op"] == "rollback"
    meta["version"] = "0.4.0"
    meta["permissions"] = ["selection.read"]
    manifest.write_text(json.dumps(meta), encoding="utf8")
    promoted = cli("promote", "sample", "--base", first, "--reason", "narrow permissions")["after"]
    cli("promote", "sample", "--base", first, "--reason", "stale", fail=True)
    meta["version"] = "0.5.0"
    meta["permissions"].append("selection.append")
    manifest.write_text(json.dumps(meta), encoding="utf8")
    cli("promote", "sample", "--base", promoted, "--reason", "expanded", fail=True)
    assert cli("inspect", "sample")["version"] == "0.4.0"
    assert cli("history", "sample")[-1]["op"] == "denied"
    wider = cli("test", "sample")["digest"]
    cli("install", "sample", "--digest", wider)
    cli("enable", "sample@0.5.0", fail=True)
    cli("enable", "sample@0.5.0", "--approve-digest", first, fail=True)
    cli("rollback", "sample", "--to", "0.1.0", fail=True)
    assert cli("inspect", "sample")["version"] == "0.4.0"
    cli("disable", "sample")
    cli("enable", "sample@0.5.0", fail=True)
    cli("enable", "sample@0.5.0", "--approve-digest", wider)
    assert cli("history", "sample")[-1]["detail"]["reviewed"]
    cli("enable", "sample@0.4.0")
    (root / "home" / "plugins" / "objects" / promoted).write_text("modified")
    cli("inspect", "sample", fail=True)
    cli("disable", "sample")
    assert not cli("discover")
    conn = sqlite3.connect(root / "home" / "plugins" / "registry.sqlite")
    assert conn.execute("SELECT seq FROM checked_head").fetchone()[0] > 1
    for change in ["DELETE FROM events WHERE seq=1",
                   "INSERT OR REPLACE INTO events VALUES(1,'{}','invalid')"]:
        conn.execute(change)
        assert not conn.execute("SELECT * FROM checked_head").fetchall()
        conn.rollback()
    conn.execute("UPDATE events SET body='{}' WHERE seq=1")
    assert not conn.execute("SELECT * FROM checked_head").fetchall()
    conn.commit()
    conn.close()
    cli("history", "sample", fail=True)
    cli("enable", "sample@0.1.0", fail=True)
print("ALL PASS")
