"""Regression suites: serve this folder, run every suite against one aib binary, report.

    python tests/run_all.py [path-to-aib] [suite ...]

Default binary: target/release/aib(.exe) (or the AIB_EXE variable). Needs Chrome or Edge.
Each suite prints PASS/FAIL lines and ends with ALL PASS; this script fails when one does not.
The suites use their own temporary browser profiles and sessions, and clean up after themselves.
"""
import os, subprocess, sys, tempfile, threading, time
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
# Opt-in integration tests require the separate Hub binary, PostgreSQL and Python clients.
HUB_SUITES = {"hub_acceptance": "acceptance.py", "hub_routing": "routing.py"}
SUITES = [
    "gateway_test", "node_test", "speed_test", "plugin_verifier", "plugin_evolution", "plugin_journey", "plugin_sdk", "plugin_test", "plugin_audit_test", "plugin_baseline",
    "cli_test", "cli_dev_test", "actiondiff_test", "forms_test", "fold_test",
    "gaps_test", "generic_test", "scroll_rows_test", "recover_test", "tabs_test", "remote_test", "mcp_session_test", "extract_test", "ads_test", "memory_test",
]


def default_exe():
    name = "aib.exe" if os.name == "nt" else "aib"
    return os.environ.get("AIB_EXE") or os.path.join(ROOT, "target", "release", name)


def running_sessions(exe, env=None):
    r = subprocess.run([exe, "status"], capture_output=True, text=True, encoding="utf-8", errors="replace", env=env)
    return {l.split(":")[0] for l in r.stdout.splitlines() if ": running (" in l or ": busy (" in l}


def serve():
    class Quiet(SimpleHTTPRequestHandler):
        def __init__(self, *a, **k):
            super().__init__(*a, directory=HERE, **k)

        def log_message(self, *a):
            pass

    class Srv(ThreadingHTTPServer):
        def handle_error(self, *a):  # a browser closing a connection in the middle of a request is normal
            pass

    srv = Srv(("127.0.0.1", 0), Quiet)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    return srv, f"http://127.0.0.1:{srv.server_port}"


def main():
    args = sys.argv[1:]
    exe = default_exe()
    if args and (os.path.isfile(args[0]) or args[0].lower().endswith((".exe", "aib"))):
        exe, args = os.path.abspath(args.pop(0)), args
    suites = args or SUITES
    unknown = [s for s in suites if s not in SUITES and s not in HUB_SUITES]
    if unknown or not os.path.isfile(exe):
        print(f"usage: python tests/run_all.py [aib binary] [{'|'.join([*SUITES, *HUB_SUITES])}] (binary: {exe}, exists: {os.path.isfile(exe)})")
        return 2
    # Keep evidence, profiles and the suites' own temporary files outside the served fixtures.
    with tempfile.TemporaryDirectory(prefix="aib-tests-") as tmp:
        env = dict(os.environ, AIB_PROFILE="temp", AIB_HOME=os.path.join(tmp, "home"),
                   AIB_EVIDENCE=os.path.join(tmp, "evidence"), TMPDIR=tmp, TEMP=tmp, TMP=tmp)
        env.pop("AIB_REMOTE", None)
        srv, base = serve()
        try:
            return run_suites(exe, suites, base, env)
        finally:
            srv.shutdown()
            srv.server_close()
            # This AIB_HOME belongs exclusively to this run.
            for name in running_sessions(exe, env):
                subprocess.run([exe, "stop", "--session", name], capture_output=True, env=env)


def run_suites(exe, suites, base, env):
    failed = []
    for name in suites:
        t = time.time()
        try:
            command = [sys.executable, os.path.join(HERE, name + ".py"), exe, base]
            if name in HUB_SUITES:
                hub = os.path.join(os.path.dirname(exe), "aib-hub" + (".exe" if os.name == "nt" else ""))
                command = [sys.executable, os.path.join(ROOT, "hub", "tests", HUB_SUITES[name])]
                command.extend([hub, exe] if name == "hub_acceptance" else [exe])
            r = subprocess.run(command, capture_output=True, text=True, encoding="utf-8", errors="replace", env=env, cwd=ROOT, timeout=600)
            out = r.stdout + r.stderr
            if r.returncode:
                out += f"\nFAIL exit code {r.returncode}"
        except subprocess.TimeoutExpired as e:
            out = f"FAIL timed out after 600 s\n{e.stdout or ''}"
        bad = [l for l in out.splitlines() if l.startswith("FAIL")]
        ok = "ALL PASS" in out and not bad
        print(f"{'ok  ' if ok else 'FAIL'} {name} ({time.time() - t:.0f} s)")
        if not ok:
            failed.append(name)
            print("\n".join("     " + l for l in (bad or out.splitlines()[-8:])[:12]))
    print(f"\n{len(suites) - len(failed)}/{len(suites)} suites passed" + (f"; failed: {', '.join(failed)}" if failed else ""))
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
