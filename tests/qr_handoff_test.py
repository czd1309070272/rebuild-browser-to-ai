"""Verify the native QR viewer with synthetic login images."""
import json
import os
from pathlib import Path
import subprocess
import sys
import time
from urllib.error import HTTPError
from urllib.parse import urlsplit
from urllib.request import urlopen


def get(url):
    with urlopen(url, timeout=3) as response:
        assert response.headers["Cache-Control"] == "no-store"
        return response.read()


def missing(url):
    try:
        get(url)
    except HTTPError as error:
        assert error.code == 404
    else:
        raise AssertionError(f"Unexpected response from {url}")


exe, base = sys.argv[1:3]
env = dict(os.environ, AIB_DEV="1", AIB_PROFILE="temp", AIB_HEADED="0",
           AIB_VISION="1", AIB_EVIDENCE="off")

def cli(*args, check=True):
    result = subprocess.run([exe, "--session", "qr-cli-test", *args], env=env,
                            capture_output=True, encoding="utf-8", timeout=45)
    if check:
        assert result.returncode == 0, (args, result.stderr)
    return result

def wait_for(read, match):
    deadline = time.monotonic() + 20
    while time.monotonic() < deadline:
        value = read()
        if match(value):
            return value
        time.sleep(0.25)
    raise AssertionError("Timed out waiting for viewer state")

try:
    cli("open", base + "/qr-handoff.html")
    rejected = cli("qr-handoff", check=False)
    assert rejected.returncode != 0 and not rejected.stdout, (rejected.stdout, rejected.stderr)
    cli("evaluate", "showCode(0)")
    link = cli("qr-handoff", "--success-path", "/qr-handoff.html").stdout.strip()
    assert link.startswith("http://127.0.0.1:") and get(link)
    url = urlsplit(link)
    missing(f"{url.scheme}://{url.netloc}/state")
    missing(link + "image")

    def state():
        return json.loads(get(link + "state"))

    first = state()
    assert first["status"] == "scan" and first["version"]
    old_url = link + "image?v=" + first["version"]
    first_png = get(old_url)
    assert first_png.startswith(b"\x89PNG\r\n\x1a\n")
    assert cli("qr-handoff", check=False).returncode != 0

    cli("evaluate", "showCode(1, false)")
    second = wait_for(state, lambda s: s["version"] and s["version"] != first["version"])
    new_url = link + "image?v=" + second["version"]
    second_png = get(new_url)
    assert second_png.startswith(b"\x89PNG\r\n\x1a\n") and second_png != first_png
    missing(old_url)
    cli("evaluate", "finishLogin()")
    assert wait_for(state, lambda s: s["status"] == "complete")["version"] is None
    missing(new_url)
    assert not list((Path(env["AIB_HOME"]) / "daemon/shots").glob("qr-cli-test-*"))
    cli("qr-handoff", "stop")
    try:
        get(link)
    except OSError:
        pass
    else:
        raise AssertionError("Stopped viewer still responds")
    cli("evaluate", "embedCode()")
    framed = wait_for(lambda: cli("qr-handoff", check=False), lambda r: r.returncode == 0)
    framed_link = framed.stdout.strip()
    framed_state = json.loads(get(framed_link + "state"))
    assert framed_state["status"] == "scan"
    assert get(framed_link + "image?v=" + framed_state["version"]) == first_png
    assert not list((Path(env["AIB_HOME"]) / "daemon/shots").glob("qr-cli-test-*"))
finally:
    cli("stop", check=False)
    if os.name == "nt":
        # The stop reply arrives before Chrome exits and the daemon releases its lock.
        lock = Path(env["AIB_HOME"]) / "daemon/qr-cli-test.lock"

        def unlocked():
            try:
                with lock.open("rb"):
                    return True
            except FileNotFoundError:
                return True
            except PermissionError:
                return False

        wait_for(unlocked, bool)
print("ALL PASS")
