#!/usr/bin/env python3
"""Run one round-robin shard of each Rust test binary that `cargo test` starts.

Cargo starts it instead of the test binary when CARGO_TARGET_<TRIPLE>_RUNNER is
"python <this file>"; the folder and environment of the test stay those of cargo.
HIVE_TEST_SHARD=K/N selects the shard: the tests are sorted by name and test i
(from 0) runs in shard (i mod N) + 1, so each test runs in exactly one shard.
"""
from __future__ import annotations

import os
import subprocess
import sys

# Windows allows 32,767 characters in one command line.
MAX_COMMAND = 28_000 if os.name == "nt" else 500_000


def parse_shard(value: str) -> tuple[int, int]:
    index, _, total = value.partition("/")
    if not (index.isdigit() and total.isdigit() and 1 <= int(index) <= int(total)):
        raise ValueError(f"HIVE_TEST_SHARD must look like K/N with 1 <= K <= N, not {value!r}")
    return int(index), int(total)


def listed(text: str) -> list[str]:
    return sorted(line.removesuffix(": test") for line in text.splitlines() if line.endswith(": test"))


def select(tests: list[str], index: int, total: int) -> list[str]:
    return [test for position, test in enumerate(tests) if position % total == index - 1]


def batches(tests: list[str], limit: int = MAX_COMMAND) -> list[list[str]]:
    result: list[list[str]] = []
    size = limit
    for test in tests:
        if size + len(test) + 3 > limit:
            result.append([])
            size = 0
        result[-1].append(test)
        size += len(test) + 3
    return result


def main(arguments: list[str]) -> int:
    index, total = parse_shard(os.environ.get("HIVE_TEST_SHARD", ""))
    binary, *options = arguments
    if options:
        print(f"cargo-shard-runner: test options are not supported: {options}", file=sys.stderr)
        return 2
    listing = subprocess.run([binary, "--list", "--format", "terse"], check=False, stdout=subprocess.PIPE,
                             encoding="utf-8")
    if listing.returncode:
        print(f"cargo-shard-runner: cannot list the tests of {binary}", file=sys.stderr)
        return listing.returncode
    tests = listed(listing.stdout)
    chosen = select(tests, index, total)
    print(f"shard {index}/{total}: {len(chosen)} of {len(tests)} tests", flush=True)
    codes = [subprocess.run([binary, "--exact", *batch], check=False).returncode for batch in batches(chosen)]
    return next((code for code in codes if code), 0)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
