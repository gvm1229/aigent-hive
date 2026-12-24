#!/usr/bin/env python3
"""Check the canonical active plan; --summary prints its counts, which no file stores."""

import argparse
import json
from pathlib import Path
import sys

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from scripts.plan_state import PlanError, check_no_stored_summary, load_plan, summary


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=ROOT)
    parser.add_argument("--summary", action="store_true", help="print the counts and open items as Markdown")
    parser.add_argument("--release", action="store_true")
    args = parser.parse_args()
    try:
        plan = load_plan(args.root)
        reopened = [item.id for item in plan.criteria.values() if item.state == "reopened"]
        if args.release and (reopened or plan.warnings):
            print(json.dumps({"status": "invalid", "message": "release blocked by reopened criteria",
                              "reopened": reopened, "warnings": plan.warnings}, ensure_ascii=False))
            return 1
        check_no_stored_summary(args.root)
        if args.summary:
            sys.stdout.reconfigure(encoding="utf-8")
            print(summary(plan), end="")
        else:
            print(json.dumps({"status": "valid", "version": plan.version, "criteria": len(plan.criteria),
                              "warnings": plan.warnings}, ensure_ascii=False))
        return 0
    except (PlanError, OSError) as error:
        print(json.dumps({"status": "invalid", "message": str(error)}, ensure_ascii=False))
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
