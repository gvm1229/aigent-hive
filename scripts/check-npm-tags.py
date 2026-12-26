#!/usr/bin/env python3
"""Wait until npm shows one channel tag at one version for every named package (OV170-379).

npm accepts a publication minutes before its public documents show it, and each package appears at
its own time. One deadline covers all packages. Only reads the registry: `npm publish --tag` already
writes the version and its tag together, so a late tag needs time, not a second write.
"""

from __future__ import annotations

import argparse
import subprocess
import sys
import time
from typing import Callable

FIRST_DELAY = 10
MAX_DELAY = 60
READ_TIMEOUT = 60


def read_tag(package: str, tag: str) -> str:
    """The tag's version, or an empty string when npm cannot answer now."""
    try:
        # --prefer-online: npm must not answer from its local cache.
        result = subprocess.run(["npm", "view", "--prefer-online", package, f"dist-tags.{tag}"],
                                capture_output=True, text=True, timeout=READ_TIMEOUT, check=False)
    except subprocess.TimeoutExpired:
        return ""
    return result.stdout.strip() if result.returncode == 0 else ""


def wait(packages: list[str], tag: str, version: str, deadline: float,
         read: Callable[[str, str], str] = read_tag, sleep: Callable[[float], None] = time.sleep,
         now: Callable[[], float] = time.time) -> dict[str, str]:
    """Return the packages still late at the deadline with the version each one shows."""
    late = dict.fromkeys(packages, "")
    delay = FIRST_DELAY
    while True:
        late = {package: seen for package in late if (seen := read(package, tag)) != version}
        remaining = deadline - now()
        if not late or remaining <= 0:
            return late
        print(f"waiting for {tag}={version}: {', '.join(late)}", flush=True)
        sleep(min(delay, remaining))
        delay = min(delay * 2, MAX_DELAY)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tag", required=True)
    parser.add_argument("--version", required=True)
    parser.add_argument("--deadline", type=int, required=True, help="Unix time in seconds")
    parser.add_argument("packages", nargs="+")
    args = parser.parse_args(argv)
    late = wait(args.packages, args.tag, args.version, args.deadline)
    if not late:
        print(f"{args.tag}={args.version}: {', '.join(args.packages)}")
        return 0
    for package, seen in late.items():
        print(f"::error::{package} {args.tag} tag did not reach {args.version} (npm shows {seen or 'no answer'})")
    print(f"::error::Do not rerun this job. When `npm view <package> dist-tags.{args.tag}` shows {args.version} for "
          "the packages above, start this workflow again with the same inputs and recover_published_packages=true.")
    return 6


if __name__ == "__main__":
    sys.exit(main())
