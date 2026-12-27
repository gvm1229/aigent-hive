"""Stand-in for Tart: `<state folder> <mode>` first, then the arguments of a real `tart` call.

Modes: pass, cell-fails, no-agent, clone-fails, undeletable, hangs. Every call is logged."""

import json
import sys
import time
from pathlib import Path

state, mode, args = Path(sys.argv[1]), sys.argv[2], sys.argv[3:]
machines = state / "machines"
with (state / "calls.jsonl").open("a", encoding="utf-8") as log:
    log.write(json.dumps(args) + "\n")


def running(name):
    return (state / f"{name}.running").exists()


if args[0] == "list":
    print(json.dumps([{"Name": path.name, "Running": running(path.name), "Source": "local"}
                      for path in machines.iterdir()]))
elif args[0] == "clone":
    if mode == "clone-fails":
        sys.exit("no space left")
    (machines / args[2]).mkdir()
elif args[0] == "run":
    flag = state / f"{args[-1]}.running"
    flag.touch()
    deadline = time.monotonic() + 60
    while flag.exists() and time.monotonic() < deadline:
        time.sleep(0.02)
elif args[0] == "stop":
    (state / f"{args[1]}.running").unlink(missing_ok=True)
elif args[0] == "delete":
    if mode != "undeletable":
        for path in (machines / args[1]).iterdir():
            path.unlink()
        (machines / args[1]).rmdir()
elif args[0] == "exec":
    rest = args[1:]
    name = rest[1] if rest[0] == "-i" else rest[0]
    machine, text = machines / name, " ".join(rest)
    if not running(name) or mode == "no-agent":
        sys.exit(1)
    if "/usr/bin/tar -xf -" in text:
        (machine / "commit.tar").write_bytes(sys.stdin.buffer.read())
    elif '> "$1/clone.json"' in text:
        (machine / "clone.json").write_bytes(sys.stdin.buffer.read())
        (state / f"marker-{name}.json").write_bytes((machine / "clone.json").read_bytes())
    elif "run_cell.py" in text:
        if mode == "hangs":
            (state / "cell-started").touch()
            time.sleep(60)
        verdict = "fail" if mode == "cell-fails" else "pass"
        (machine / "receipt.json").write_text(json.dumps({"verdict": verdict}), encoding="utf-8")
        print("cell output")
        sys.exit(verdict == "fail")
    elif "/bin/cat" in text:
        sys.stdout.write((machine / "receipt.json").read_text(encoding="utf-8"))
