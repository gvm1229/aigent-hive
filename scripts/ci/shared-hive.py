#!/usr/bin/env python3
"""Hand the `hive` built once in a CI run to the other jobs of the same run (OV170-289).

    shared-hive.py pack     copy target/debug/hive into the folder and describe it
    shared-hive.py install  check the description, then copy the file back to target/debug

`install` refuses a file that another commit or operating system built, and a file whose
bytes differ from the described SHA-256: a job never tests a stale or damaged binary.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import platform
import shutil
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
NAME = "hive.exe" if os.name == "nt" else "hive"
RECORD = "hive.json"


class SharedHiveError(RuntimeError):
    """The shared binary is missing, stale or damaged."""


def digest(path: Path) -> str:
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def commit() -> str:
    value = os.environ.get("GITHUB_SHA", "")
    if not value:
        raise SharedHiveError("GITHUB_SHA is not set: the commit of the binary is unknown")
    return value


def pack(folder: Path, *, root: Path = ROOT) -> dict[str, object]:
    source = root / "target" / "debug" / NAME
    if not source.is_file():
        raise SharedHiveError(f"no built binary at {source}")
    folder.mkdir(parents=True, exist_ok=True)
    shutil.copy2(source, folder / NAME)
    record = {"schema_version": 1, "commit": commit(), "system": platform.system(), "file": NAME,
              "sha256": digest(folder / NAME), "bytes": (folder / NAME).stat().st_size}
    (folder / RECORD).write_text(json.dumps(record, indent=2) + "\n", encoding="utf-8")
    return record


def install(folder: Path, *, root: Path = ROOT) -> Path:
    try:
        record = json.loads((folder / RECORD).read_text(encoding="utf-8"))
    except (OSError, ValueError) as error:
        raise SharedHiveError(f"cannot read {folder / RECORD}: {error}") from error
    expected = {"schema_version": 1, "commit": commit(), "system": platform.system(), "file": NAME}
    for key, value in expected.items():
        if record.get(key) != value:
            raise SharedHiveError(f"shared binary has {key}={record.get(key)!r}, this job needs {value!r}")
    source = folder / NAME
    if not source.is_file() or digest(source) != record.get("sha256"):
        raise SharedHiveError(f"{source} does not have the described SHA-256 {record.get('sha256')}")
    target = root / "target" / "debug" / NAME
    target.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(source, target)
    target.chmod(0o755)
    if digest(target) != record["sha256"]:
        raise SharedHiveError(f"{target} changed while it was copied")
    return target


def main(arguments: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("action", choices=("pack", "install"))
    parser.add_argument("--folder", type=Path, default=ROOT / "target" / "shared-hive")
    parsed = parser.parse_args(arguments)
    try:
        if parsed.action == "pack":
            record = pack(parsed.folder)
            print(f"shared-hive: packed {record['file']} sha256:{record['sha256']} commit {record['commit']}")
        else:
            print(f"shared-hive: installed {install(parsed.folder)}")
    except SharedHiveError as error:
        print(f"shared-hive: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
