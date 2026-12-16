"""Isolated H3 acceptance. Uses only a disposable PostgreSQL cluster and loopback."""
from contextlib import contextmanager
import json, os, secrets, socket, subprocess as sp, sys, tempfile, time
from pathlib import Path
import requests
from websockets.sync.client import connect

ROOT=Path(__file__).resolve().parents[1]
def port():
    with socket.socket() as s:
        s.bind(("127.0.0.1",0))
        return s.getsockname()[1]

@contextmanager
def service(binary):
    with tempfile.TemporaryDirectory(prefix="aib-hub-") as tmp:
        base=Path(tmp)
        pg_port=port()
        pw=secrets.token_hex(24)
        data=base/"db"
        (base/"password").write_text(pw)
        sp.run(["initdb","-U","testuser","--locale=C","-E","UTF8","-A","scram-sha-256","--pwfile",str(base/"password"),"-D",str(data)],check=True,stdout=sp.DEVNULL)
        ctl=["pg_ctl","-D",str(data)]
        sp.run(ctl+["-l",str(base/"postgres.log"),"-o",f"-h 127.0.0.1 -p {pg_port}","-w","start"],check=True,stdout=sp.DEVNULL)
        try:
            addr=f"127.0.0.1:{port()}"
            admins={s:secrets.token_hex(32) for s in ("east","west")}
            env=dict(os.environ,DATABASE_URL=f"postgresql://testuser:{pw}@127.0.0.1:{pg_port}/postgres",AIB_HUB_BIND=addr,AIB_HUB_ADMINS=json.dumps(admins))
            with sp.Popen([binary],cwd=ROOT,env=env) as server:
                try:
                    for _ in range(100):
                        if server.poll() is not None:raise RuntimeError("Hub startup failed")
                        try:
                            if requests.get("http://"+addr+"/api/overview",timeout=1).status_code==401:break
                        except requests.ConnectionError:pass
                        time.sleep(.1)
                    else:raise RuntimeError("startup timeout")
                    yield addr,admins,base
                finally:
                    server.terminate()
                    server.wait(timeout=10)
        finally:
            sp.run(ctl+["-w","stop","-m","fast"],check=True,stdout=sp.DEVNULL)

def verify(addr,admins,base):
    def api(token,route="overview",status=200,**data):
        r=requests.request("POST" if data else "GET","http://"+addr+"/api/"+route,headers={"Authorization":"Bearer "+token},json=data or None,timeout=5)
        assert r.status_code==status,(route,r.status_code,status)
        return r.json() if status==200 else None
    def register(name):
        code=api(admins["east"],"manage",op="invite")["token"]
        token=api(code,"register",gateway=name,label=name)["token"]
        api(code,"register",status=403,gateway=name,label=name)
        return token
    def send(ws,devices):
        ws.send(json.dumps([dict(id=i,label=i,online=True) for i in devices]))
        assert ws.recv(timeout=5)=="ok"
    def link(token):
        return connect("ws://"+addr+"/api/link",additional_headers={"Authorization":"Bearer "+token},open_timeout=5)
    admin=admins["east"]
    other=admins["west"]
    agent=api(admin,"manage",op="agent",actor="test")["token"]
    t1,t2=register("one"),register("two")
    with link(t1) as first,link(t2) as second:
        send(first,["a","b"])
        send(second,["c"])
        snapshot=api(admin)
        assert len(snapshot["gateways"])==2 and len(snapshot["devices"])==3
        assert not api(other)["devices"] and not api(agent)["devices"]
        api(other,"manage",status=403,op="grant",actor="test",device="a")
        api(agent,"manage",status=403,op="invite")
        api(admin,"manage",op="grant",actor="test",device="a")
        assert [d["id"] for d in api(agent)["devices"]]==["a"]
        api(admin,"manage",op="revoke",actor="test",device="a")
        assert not api(agent)["devices"]
        api(admin,"manage",op="grant",actor="test",device="a")
        send(first,["b"])
        assert not api(agent)["devices"] and not api(admin)["grants"]
        assert agent not in json.dumps(api(admin)["events"])
        # Simulate losing a gateway after dispatch but before the operation reply.
        from concurrent.futures import ThreadPoolExecutor
        api(admin,"manage",op="grant",actor="test",device="c")
        request=dict(id="uncertain",action="open",device="c")
        with ThreadPoolExecutor(1) as pool:
            pending=pool.submit(api,agent,"execute",**request)
            assert json.loads(second.recv(timeout=5))["id"]=="uncertain"
            second.close()
            assert pending.result(timeout=6)["status"]=="unknown"
        duplicate=api(agent,"execute",**request)
        assert duplicate["duplicate"] and duplicate["status"]=="unknown"
        if os.environ.get("AIB_HUB_SCREEN"):
            from playwright.sync_api import sync_playwright
            with sync_playwright() as pw:
                browser=pw.chromium.launch(channel="msedge",headless=True)
                page=browser.new_page(viewport={"width":1280,"height":850})
                page.goto("http://"+addr)
                page.locator('input[type=password]').fill(admin)
                page.get_by_role("button",name="进入工作区").click()
                page.get_by_text("one",exact=True).first.wait_for(timeout=6000)
                page.screenshot(path=os.environ["AIB_HUB_SCREEN"])
                browser.close()
    for _ in range(30):
        if not any(g["online"] for g in api(admin)["gateways"]):break
        time.sleep(.1)
    else:raise AssertionError("stale status")
    api(admin,"manage",op="disconnect",device="two")
    api(t2,status=403)
    print("Hub acceptance passed: enrollment, two gateways, workspace isolation, grants, revocation, disconnect, audit")

def real(addr,admins,base,exe):
    env=dict(os.environ,AIB_HOME=str(base/"gateway-home"))
    env.pop("AIB_REMOTE",None)
    h={"Authorization":"Bearer "+admins["west"]}
    api="http://"+addr+"/api/"
    def command(*args,stdin=None):
        return sp.run([exe,"gateway",*args],input=stdin,capture_output=True,env=env,check=True,timeout=15).stdout
    def until(test):
        for _ in range(85):
            snapshot=requests.get(api+"overview",headers=h,timeout=3).json()
            if test(snapshot):return
            time.sleep(.2)
        raise AssertionError("gateway timeout")
    invite=requests.post(api+"manage",headers=h,json={"op":"invite"},timeout=3).json()["token"]
    try:
        command("join","http://"+addr,"office",stdin=invite.encode()+b"\n")
        until(lambda s: s["gateways"] and s["gateways"][0]["online"] and not s["devices"])
        command("share-host")
        until(lambda s: len(s["devices"])==1)
        command("unshare-host")
        until(lambda s: not s["devices"])
        command("leave")
        until(lambda s: not s["gateways"][0]["online"])
        print("Real gateway passed: registered, initially private, explicit share, unshare, leave")
    finally:
        command("stop")
        time.sleep(5)

if __name__=="__main__":
    with service(str(Path(sys.argv[1]).resolve())) as args:
        verify(*args)
        if len(sys.argv)>2:real(*args,str(Path(sys.argv[2]).resolve()))
    print("ALL PASS")
