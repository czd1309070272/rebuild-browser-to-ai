"""Gateway uses isolated homes and loopback only. No shared user registry."""
import json, os, socket, subprocess as sp, sys, tempfile
from pathlib import Path

def check(exe, proc, env, address):
    def gw(*args, ok=True):
        r=sp.run([exe, "gateway", *args], env=env, capture_output=True, text=True, encoding="utf8", timeout=15)
        assert (r.returncode == 0) == ok, (args, r.stderr)
        return r.stdout.strip()

    line=proc.stdout.readline().decode().strip()
    assert line.startswith("READY "),line
    device=line.split()[1]
    code=gw("code", device)
    assert not json.loads(gw("list"))["nodes"]
    with sp.Popen([exe, "gateway","pair",device,address,"Test"],env=env,stdout=sp.PIPE,stderr=sp.PIPE) as pair:
        prompt=proc.stdout.readline().decode().split()
        assert prompt[:2]==["PAIR",code],prompt
        proc.stdin.write((prompt[2]+"\n").encode())
        proc.stdin.flush()
        out,err=pair.communicate(timeout=15)
        assert pair.returncode==0,(out,err)
    assert json.loads(gw("list"))["nodes"][0]["online"]
    gw("pair",device,address,ok=False)
    # Only the operator-selected LAN trial depends on multicast.
    record=Path(env["AIB_HOME"])/"gateway"/"nodes"/device
    saved=record.read_bytes()
    if not address.startswith("127."):
        data=json.loads(saved)
        data["address"]="127.0.0.1:1"
        record.write_text(json.dumps(data),encoding="utf8")
        found=json.loads(gw("scan"))
        assert device not in found["candidates"]
        assert len(found["nodes"])==1 and found["nodes"][0]["node"]["address"]==address,found
        print("address rediscovery OK")
    with tempfile.TemporaryDirectory() as other:
        # Only public registry metadata is present. A different local identity is refused.
        second=Path(other)/"gateway"/"nodes"/device
        second.parent.mkdir(parents=True)
        second.write_bytes(saved)
        r=sp.run([exe,"gateway","health",device],env=dict(env,AIB_HOME=other),capture_output=True,timeout=10)
        assert r.returncode!=0
    proc.stdin.write(b"pause\n")
    proc.stdin.flush()
    assert proc.stdout.readline().strip()==b"PAUSED"
    gw("health",device,ok=False)
    proc.stdin.write(b"resume\n")
    proc.stdin.flush()
    assert proc.stdout.readline().strip()==b"RESUMED"
    assert gw("open",device)=="ready"
    assert "AIB-H1" in gw("read",device)
    gw("pause",device)
    gw("read",device,ok=False)
    gw("resume",device)
    assert gw("screenshot",device).startswith("iVBOR")
    assert gw("close",device)=="closed"
    if os.getenv("AIB_TEST_GATEWAY_WINDOW"):
        settings=dict(env,AIB_LAUNCHER_TAB="5",AIB_EXE=str(exe),AIB_LAUNCHER_SHOT=os.environ["AIB_TEST_GATEWAY_WINDOW"])
        gw("start")
        try:
            sp.run([exe.with_name("aib-launcher.exe")],env=settings,check=True,timeout=18)
            assert json.loads(gw("list"))["watching"]
            assert "open" in gw("health",device)
        finally:
            gw("stop")
            import time
            time.sleep(4)
    gw("revoke",device)
    assert not json.loads(gw("list"))["nodes"]
    gw("read",device,ok=False)
    record.write_bytes(saved)
    gw("health",device,ok=False)
    print("ALL PASS",device[:8])

def main():
    exe=Path(sys.argv[1]).resolve()
    node=exe.with_name("aib-node"+exe.suffix)
    with tempfile.TemporaryDirectory() as tmp:
        env=dict(os.environ,AIB_HOME=str(Path(tmp)/"gw"))
        env.pop("AIB_REMOTE",None)
        with socket.socket() as sock:
            sock.bind(("127.0.0.1",0))
            address="127.0.0.1:"+str(sock.getsockname()[1])
        with sp.Popen([node,"--listen",address],env=dict(env,AIB_HOME=str(Path(tmp)/"node")),stdin=sp.PIPE,stdout=sp.PIPE) as proc:
            try:
                check(exe,proc,env,address)
            finally:
                proc.stdin.close()
                proc.wait(timeout=15)
if __name__=="__main__":
    main()
