"""Run one authorized, preview-only UAT rehearsal on the browser host."""
import argparse
import base64
from datetime import datetime
import json
from pathlib import Path
import re
import subprocess
import time


def require(condition, message):
    if not condition:
        raise ValueError(message)


def validate(c):
    require(c.get("submit") is False, "submit must be false")
    for key in ("sshConfig", "host", "computer", "session"):
        require(re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_.-]{0,80}", c[key]), key)
    require("home" not in c, "remove home, the installed AIB is used")
    require(re.fullmatch("[a-f0-9]{64}", c["digest"]), "invalid plugin digest")
    people = c["employees"]
    require(isinstance(people, list) and 1 <= len(people) <= 5 and len(set(people)) == len(people), "1-5 unique employees")
    for text in [*people, *(c[k] for k in ("title","body","filter","tag","asset"))]:
        require(isinstance(text, str) and text.strip() and text.isprintable() and len(text) <= 500, "invalid text")
    require(all(" / " in path for path in people), "full employee paths required")
    require("UAT" in c["title"] and "UAT" in c["body"], "test data only")
    for key in ("start","end","sendAt","endAt"):
        fmt = "%Y-%m-%d" if key in ("start","end") else "%Y-%m-%d %H:%M:%S"
        require(datetime.strptime(c[key], fmt).strftime(fmt) == c[key], key)
    require(c["start"][:7] == c["end"][:7] and c["start"] < c["end"] < c["sendAt"][:10]
            and c["sendAt"] < c["endAt"], "invalid date range")


def main():
    p = argparse.ArgumentParser()
    p.add_argument("config", type=Path)
    p.add_argument("--replace-uat-draft", action="store_true")
    args = p.parse_args()
    c = json.loads(args.config.read_text(encoding="utf-8-sig"))
    validate(c)
    if not args.replace_uat_draft:
        print("Config valid. No browser actions.")
        return
    ssh_config = Path.home()/".ssh"/c["sshConfig"]
    require(ssh_config.is_file(), "missing SSH profile")
    # Keep all user data out of shell source, command lines and remote script files.
    loader = """$ErrorActionPreference='Stop'
[Console]::OutputEncoding=[Text.Encoding]::UTF8
function Read-Payload { [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String([Console]::ReadLine())) }
try {
    $code=Read-Payload
    $cfg=Read-Payload | ConvertFrom-Json
    & ([scriptblock]::Create($code)) $cfg
} catch { [Console]::WriteLine("Stopped at line $($_.InvocationInfo.ScriptLineNumber): $($_.Exception.Message)"); exit 1 }
"""
    cmd = ["ssh","-T","-o","BatchMode=yes","-o","StrictHostKeyChecking=yes","-o","ConnectTimeout=8",
           "-F",str(ssh_config),c["host"],"powershell -NoProfile -NonInteractive -EncodedCommand "+
           base64.b64encode(loader.encode("utf-16le")).decode()]
    payload = b"".join(base64.b64encode(data)+b"\n" for data in (
        Path(__file__).with_name("form.ps1").read_bytes(), json.dumps(c).encode()))
    start = time.monotonic()
    result = subprocess.run(cmd, input=payload, stdout=subprocess.PIPE, timeout=120)
    print(result.stdout.decode("utf8",errors="replace").strip())
    print(f"Host round trip {time.monotonic()-start:.2f}s")
    if result.returncode or b"VERIFIED_NO_SUBMIT" not in result.stdout:
        raise SystemExit("Incomplete. Check current session before any retry.")


if __name__ == "__main__":
    main()
