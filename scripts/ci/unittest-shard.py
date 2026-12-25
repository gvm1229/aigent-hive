#!/usr/bin/env python3
"""Run one round-robin shard of the tests in the named unittest modules.

Usage: unittest-shard.py --shard K/N MODULE [MODULE ...]

Tests are sorted by id and test i (from 0) runs in shard (i mod N) + 1, so each
test runs in exactly one shard and long classes spread over all shards. A module
that fails to import is reported in every shard, so it can never pass unnoticed.
"""
from __future__ import annotations

import argparse
import os
import sys
import unittest


def flatten(suite: unittest.TestSuite) -> list[unittest.TestCase]:
    tests = []
    for item in suite:
        if isinstance(item, unittest.TestSuite):
            tests.extend(flatten(item))
        else:
            tests.append(item)
    return tests


def parse_shard(value: str) -> tuple[int, int]:
    index, _, total = value.partition("/")
    try:
        index, total = int(index), int(total)
    except ValueError:
        raise argparse.ArgumentTypeError("shard must look like K/N") from None
    if not 1 <= index <= total:
        raise argparse.ArgumentTypeError("shard K/N needs 1 <= K <= N")
    return index, total


def select(tests: list[unittest.TestCase], index: int, total: int) -> list[unittest.TestCase]:
    broken = [test for test in tests if test.id().startswith("unittest.loader.")]
    ordered = sorted((test for test in tests if test not in broken), key=lambda test: test.id())
    return broken + [test for position, test in enumerate(ordered) if position % total == index - 1]


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--shard", type=parse_shard, required=True)
    parser.add_argument("--allow-empty", action="store_true",
                        help="pass when the modules have tests but this shard selected none")
    parser.add_argument("modules", nargs="+")
    args = parser.parse_args(argv)
    index, total = args.shard
    # Import test modules from the current directory, as `python -m unittest` does.
    sys.path.insert(0, os.getcwd())
    tests = flatten(unittest.defaultTestLoader.loadTestsFromNames(args.modules))
    chosen = select(tests, index, total)
    print(f"shard {index}/{total}: {len(chosen)} of {len(tests)} tests", flush=True)
    if not chosen and tests and args.allow_empty:
        return 0
    if not chosen:
        print("unittest-shard: this shard selected no test", file=sys.stderr)
        return 1
    result = unittest.TextTestRunner(verbosity=2, durations=0).run(unittest.TestSuite(chosen))
    return 0 if result.wasSuccessful() else 1


if __name__ == "__main__":
    sys.exit(main())
