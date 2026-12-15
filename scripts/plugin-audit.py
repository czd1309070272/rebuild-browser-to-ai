"""Independent audit-chain verifier. Run on a trusted host with a separate signing key."""
import argparse
import hashlib
import json
import sqlite3
import subprocess
import sys
from contextlib import closing
from pathlib import Path

NAMESPACE = "aib-plugin-audit-v1"


def check(db, device, anchor=None):
    previous = ""
    count = 0
    reached = anchor is None
    with closing(sqlite3.connect(db.resolve().as_uri() + "?mode=ro", uri=True)) as connection:
        connection.execute("PRAGMA trusted_schema=OFF")
        for seq, body, digest in connection.execute("SELECT seq,body,hash FROM events ORDER BY seq"):
            count += 1
            if seq != count or hashlib.sha256(body.encode()).hexdigest() != digest:
                raise ValueError(f"event {count}: sequence or digest mismatch")
            if json.loads(body)["prev"] != previous:
                raise ValueError(f"event {count}: parent mismatch")
            previous = digest
            if anchor and count == anchor["count"]:
                if anchor["head"] != previous:
                    raise ValueError(f"event {count}: signed history was replaced")
                reached = True
    if not reached:
        raise ValueError("history truncated before signed checkpoint")
    if not count:
        raise ValueError("no audit history")
    return dict(schema=NAMESPACE, device=device, count=count, head=previous)


def verify(args):
    data = args.checkpoint.read_bytes()
    subprocess.run(["ssh-keygen", "-Y", "verify", "-f", str(args.signers),
                    "-I", args.identity, "-n", NAMESPACE, "-s", str(args.checkpoint) + ".sig"],
                   input=data, check=True, stdout=subprocess.DEVNULL)
    anchor = json.loads(data)
    if anchor["schema"] != NAMESPACE or anchor["device"] != args.device:
        raise ValueError("checkpoint namespace or device mismatch")
    return anchor


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("db", type=Path)
    parser.add_argument("--device", required=True)
    parser.add_argument("--checkpoint", type=Path, required=True)
    modes = parser.add_subparsers(dest="mode", required=True)
    modes.add_parser("sign").add_argument("--key", type=Path, required=True)
    verifier = modes.add_parser("verify")
    verifier.add_argument("--signers", type=Path, required=True)
    verifier.add_argument("--identity", required=True)
    args = parser.parse_args()
    anchor = verify(args) if args.mode == "verify" else None
    tip = check(args.db, args.device, anchor)
    if args.mode == "sign":
        if Path(str(args.checkpoint) + ".sig").exists():
            raise ValueError("signature already exists")
        with args.checkpoint.open("xb") as f:
            f.write(json.dumps(tip, sort_keys=True).encode())
        subprocess.run(["ssh-keygen", "-Y", "sign", "-f", str(args.key),
                        "-n", NAMESPACE, str(args.checkpoint)], check=True)
    tip["signed_through"] = (anchor or tip)["count"]
    print(json.dumps(tip))


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, KeyError, sqlite3.Error, subprocess.CalledProcessError) as exc:
        sys.exit(f"audit verification failed: {exc}")
