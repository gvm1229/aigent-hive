#!/bin/sh
set -eu

# Every form compares the version texts of the source. The forms differ in the program they ask:
#   X.Y.Z                compile a development hive and ask it (minutes)
#   X.Y.Z --source-only  ask none (seconds). A later step must ask the built program.
#   X.Y.Z --binary PATH [--package-version V --release-date YYYY-MM-DD]
#                        ask the program at PATH. V and the date default to the source values.
usage() {
  echo "usage: check-release-version.sh X.Y.Z [--source-only | --binary PATH [--package-version V --release-date YYYY-MM-DD]]" >&2
  exit 2
}

[ "$#" -ge 1 ] || usage
requested=$1
shift
program=compile
binary=
package=$requested
package_date=
case "$#:${1-}" in
  0:) ;;
  1:--source-only) program=none ;;
  2:--binary) program=binary binary=$2 ;;
  6:--binary)
    [ "$3" = --package-version ] && [ "$5" = --release-date ] || usage
    program=binary binary=$2 package=$4 package_date=$6
    [ -n "$package" ] && [ -n "$package_date" ] || usage
    ;;
  *) usage ;;
esac
if ! printf '%s\n' "$requested" | awk -F. '
  NF != 3 { exit 1 }
  {
    for (part = 1; part <= 3; part += 1) {
      if ($part !~ /^(0|[1-9][0-9]*)$/) {
        exit 1
      }
    }
  }
'; then
  echo "release version must be exact X.Y.Z" >&2
  exit 2
fi

workspace=$(sed -n 's/^version = "\([^"]*\)"$/\1/p' Cargo.toml | head -n 1)
if [ -z "$workspace" ] || [ "$workspace" != "$requested" ]; then
  echo "requested release $requested differs from workspace $workspace" >&2
  exit 3
fi

release_date=$(sed -n 's/^release-date = "\([^"]*\)"$/\1/p' Cargo.toml | head -n 1)
if ! printf '%s\n' "$release_date" | grep -Eq '^[0-9]{4}-[0-9]{2}-[0-9]{2}$'; then
  echo "workspace release date must be exact YYYY-MM-DD" >&2
  exit 3
fi

# The JSON result is the same in every language; plain `--version` follows the user's setting.
case "$program" in
  compile) compiled=$(cargo run --quiet --locked -p hive-cli -- --version --output json) ;;
  binary) compiled=$("$binary" --version --output json) ;;
esac
if [ "$program" != none ]; then
  for field in "\"code\":\"hive.version\"" "\"product_version\":\"$requested\"" \
    "\"package_version\":\"$package\"" "\"release_date\":\"${package_date:-$release_date}\""; do
    case "$compiled" in
      *"$field"*) ;;
      *)
        echo "compiled CLI version differs: $compiled" >&2
        exit 3
        ;;
    esac
  done
fi

template=$(sed -n 's/^harness_version = "\([^"]*\)"$/\1/p' \
  harness/template/.hive/config/harness.toml.jinja)
source_release=$(sed -n 's/^source_release_version = "\([^"]*\)"$/\1/p' \
  harness/template/.hive/config/harness.toml.jinja)
if [ "$template" != "$requested" ] || [ "$source_release" != "$requested" ]; then
  echo "installed harness template version differs from $requested" >&2
  exit 3
fi

python_command=python3
if ! command -v "$python_command" >/dev/null 2>&1; then
  python_command=python
fi
"$python_command" - "$requested" <<'PY'
import json
import re
import sys
import tomllib
from pathlib import Path

requested = sys.argv[1]
root = Path(".")

for host in ("codex", "claude"):
    path = root / f"harness/plugins/aigent-hive/.{host}-plugin/plugin.json"
    if json.loads(path.read_text(encoding="utf-8")).get("version") != requested:
        raise SystemExit(f"{host} plugin metadata version differs from {requested}")
antigravity_plugin = root / "harness/plugins/aigent-hive/plugin.json"
if json.loads(antigravity_plugin.read_text(encoding="utf-8")).get("version") != requested:
    raise SystemExit(f"antigravity plugin metadata version differs from {requested}")
providers = (root / "harness/template/.hive/config/skill-providers.json.jinja").read_text(encoding="utf-8")
if re.findall(r'"product_version"\s*:\s*"([^"]+)"', providers) != [requested]:
    raise SystemExit(f"Copier provider metadata version differs from {requested}")

lock = tomllib.loads((root / "Cargo.lock").read_text(encoding="utf-8"))
for package in lock["package"]:
    if package["name"].startswith("hive-") and package["version"] != requested:
        raise SystemExit(
            f"Cargo.lock package {package['name']} differs from {requested}"
        )

fixture = root / f"tests/fixtures/release/versions/valid-{requested}"
manifest = json.loads(
    (fixture / "bundle-manifest.json").read_text(encoding="utf-8")
)
migration = json.loads(
    (fixture / "targets/migration-table.json").read_text(encoding="utf-8")
)
if manifest["release_version"] != requested:
    raise SystemExit("release bundle manifest version differs")
if manifest["source"]["tag"] != f"v{requested}":
    raise SystemExit("release bundle source tag differs")
if migration["target_version"] != requested:
    raise SystemExit("migration table target version differs")

current = (root / "docs/state/CURRENT.md").read_text(encoding="utf-8")
match = re.search(r"(?m)^- 제품 버전: `([^`]+)`$", current)
if match is None or match.group(1) != requested:
    raise SystemExit("CURRENT.md product version differs")

major, minor, patch = map(int, requested.split("."))
if patch:
    previous = f"{major}.{minor}.{patch - 1}"
    base = root / "harness/project-bases" / previous
    if not base.is_dir():
        raise SystemExit(
            f"missing frozen full project base for prior patch release {previous}"
        )
    import subprocess

    template_paths = subprocess.check_output(
        ["git", "ls-tree", "-r", "--name-only", f"v{previous}", "harness/template"],
        cwd=root,
        text=True,
    ).splitlines()
    mapped = {}
    for source in template_paths:
        suffix = source.removeprefix("harness/template/")
        if suffix == "AGENTS.md.jinja":
            destination = base / "AGENTS.md.template"
        elif suffix.startswith(".agents/directives/"):
            destination = base / "directives" / suffix.removeprefix(".agents/directives/")
        elif suffix.startswith(".agents/skills/"):
            destination = base / "skills" / suffix.removeprefix(".agents/skills/")
        else:
            continue
        mapped[source] = destination
    if not mapped or {path for path in base.rglob("*") if path.is_file()} != set(mapped.values()):
        raise SystemExit(f"prior patch base inventory differs from v{previous} template")
    for source, destination in mapped.items():
        release_bytes = subprocess.check_output(["git", "show", f"v{previous}:{source}"], cwd=root)
        if destination.read_bytes() != release_bytes:
            raise SystemExit(f"prior patch base bytes differ from v{previous}: {source}")
PY
