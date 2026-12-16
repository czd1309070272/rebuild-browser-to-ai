"""Hub -> authenticated AIB gateway -> opt-in local fixture and one pinned node."""
from acceptance import *
import base64

def exercise(exe,proc,env,address):
    hub=exe.with_name("aib-hub"+exe.suffix)
    with service(str(hub)) as (addr,admins,base):
        url="http://"+addr
        def local(*args,stdin=None):
            return sp.run([exe,"gateway",*args],env=env,input=stdin,capture_output=True,check=True,timeout=20).stdout.decode().strip()
        def admin(op,**kw):
            r=requests.post(url+"/api/manage",headers={"Authorization":"Bearer "+admins["east"]},json=dict(op=op,**kw),timeout=5)
            assert r.status_code==200,r.status_code
            return r.json()
        line=proc.stdout.readline().decode()
        assert line.startswith("READY "),line
        node=line.split()[1]
        gw=local("identity")
        code=local("code",node)
        with sp.Popen([exe,"gateway","pair",node,address,"test-node"],env=env,stdin=sp.DEVNULL,stdout=sp.PIPE,stderr=sp.PIPE) as pair:
            prompt=proc.stdout.readline().decode().split()
            assert prompt[:2]==["PAIR",code]
            proc.stdin.write((prompt[2]+"\n").encode())
            proc.stdin.flush()
            pair.communicate(timeout=10)
            assert pair.returncode==0
        invite=admin("invite")["token"]
        token=admin("agent",actor="reader")["token"]
        agent_env=dict(env,AIB_HUB_URL=url,AIB_HUB_TOKEN=token)
        def agent(*args,ok=True):
            r=sp.run([exe,"hub",*args],capture_output=True,env=agent_env,timeout=35)
            assert (r.returncode==0)==ok,(args,r.stderr[:220])
            if ok:return json.loads(r.stdout)
        def wait_online():
            for _ in range(100):
                if sum(1 for d in agent("list")["devices"] if d["online"])==2:return
                time.sleep(.2)
            raise AssertionError("gateway unreachable")
        try:
            local("join",url,"office",stdin=invite.encode()+b"\n")
            local("share-host")
            local("share",node)
            headers={"Authorization":"Bearer "+admins["east"]}
            for _ in range(100):
                devices=requests.get(url+"/api/overview",headers=headers,timeout=3).json()["devices"]
                if len(devices)==2:break
                time.sleep(.2)
            assert len(devices)==2
            assert not agent("list")["devices"]
            for name,device in [("host",gw),("node",node)]:
                agent("open",device,name+"1",ok=False)
                admin("grant",actor="reader",device=device)
                t=time.monotonic()
                reply=agent("open",device,name+"1")
                assert reply["status"]=="completed",reply
                assert agent("open",device,name+"1")["duplicate"]
                agent("close",device,name+"1",ok=False)
                assert "AIB-H1" in agent("read",device,name+"2")["result"]
                png=base64.b64decode(agent("screenshot",device,name+"3")["result"],validate=True)
                assert png.startswith(b"\x89PNG")
                print(name,"open/duplicate/conflict/read/png",len(png),round(time.monotonic()-t,2),"s")
                if device==node:
                    local("stop")
                    time.sleep(6)
                    assert not any(d["online"] for d in agent("list")["devices"])
                    local("start")
                    wait_online()
                    assert agent("status",device,name+"1")["status"]=="completed"
                    assert "AIB-H1" in agent("read",device,name+"4")["result"]
                    print("reconnected without replay")
                assert agent("close",device,name+"5")["result"]=="closed"
            admin("revoke",actor="reader",device=node)
            agent("status",node,"node1",ok=False)
            agent("health",node,"node6",ok=False)
            print("revocation passed")
        finally:
            local("stop")
            time.sleep(5)
            local("leave")
            local("revoke",node)
if __name__=="__main__":
    exe=Path(sys.argv[1]).resolve()
    with tempfile.TemporaryDirectory() as tmp:
        address="127.0.0.1:"+str(port())
        env=dict(os.environ,AIB_HOME=str(Path(tmp)/"gw"))
        env.pop("AIB_REMOTE",None)
        with sp.Popen([exe.with_name("aib-node"+exe.suffix),"--listen",address],env=dict(env,AIB_HOME=str(Path(tmp)/"node")),stdin=sp.PIPE,stdout=sp.PIPE) as proc:
            try:exercise(exe,proc,env,address)
            finally:
                proc.stdin.close()
                proc.wait(timeout=10)
