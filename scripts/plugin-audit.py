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


def verify(args, checkpoint):
    data = checkpoint.read_bytes()
    subprocess.run(["ssh-keygen", "-Y", "verify", "-f", str(args.signers),
                    "-I", args.identity, "-n", NAMESPACE, "-s", str(checkpoint) + ".sig"],
                   input=data, check=True, stdout=subprocess.DEVNULL)
    anchor = json.loads(data)
    if anchor["schema"] != NAMESPACE or anchor["device"] != args.device:
        raise ValueError("checkpoint namespace or device mismatch")
    return anchor


def sign(args):
    # Keep this directory under the auditor's control, separate from DB exports.
    folder = args.checkpoint.resolve().parent
    if args.db.resolve().parent in (folder, args.key.resolve().parent, args.signers.resolve().parent):
        raise ValueError("keep audit material separate from the database directory")
    device = hashlib.sha256(args.device.encode()).hexdigest()
    latest = folder / (device + ".latest")
    lock = folder / (device + ".lock")
    lock.mkdir()
    try:
        anchor = None
        if args.initial:
            if latest.exists():
                raise ValueError("device already initialized")
        else:
            anchor = verify(args, args.previous_checkpoint)
            if json.loads(latest.read_bytes()) != anchor:
                raise ValueError("previous checkpoint is stale")
        tip = check(args.db, args.device, anchor)
        if Path(str(args.checkpoint) + ".sig").exists():
            raise ValueError("signature already exists")
        data = json.dumps(tip, sort_keys=True).encode()
        with args.checkpoint.open("xb") as f:
            f.write(data)
        subprocess.run(["ssh-keygen", "-Y", "sign", "-f", str(args.key),
                        "-n", NAMESPACE, str(args.checkpoint)], check=True)
        if verify(args, args.checkpoint) != tip:
            raise ValueError("signed checkpoint changed")
        pending = lock / "pending"
        pending.write_bytes(data)
        pending.replace(latest)
        return tip
    finally:
        (lock / "pending").unlink(missing_ok=True)
        lock.rmdir()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("db", type=Path)
    parser.add_argument("--device", required=True)
    parser.add_argument("--checkpoint", type=Path, required=True)
    modes = parser.add_subparsers(dest="mode", required=True)
    signer = modes.add_parser("sign")
    signer.add_argument("--key", type=Path, required=True)
    history = signer.add_mutually_exclusive_group(required=True)
    history.add_argument("--initial", action="store_true")
    history.add_argument("--previous-checkpoint", type=Path)
    for mode in (signer, modes.add_parser("verify")):
        mode.add_argument("--signers", type=Path, required=True)
        mode.add_argument("--identity", required=True)
    args = parser.parse_args()
    if args.mode == "sign":
        tip = sign(args)
        anchor = tip
    else:
        anchor = verify(args, args.checkpoint)
        tip = check(args.db, args.device, anchor)
    tip["signed_through"] = (anchor or tip)["count"]
    print(json.dumps(tip))


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, KeyError, sqlite3.Error, subprocess.CalledProcessError) as exc:
        sys.exit(f"audit verification failed: {exc}")
