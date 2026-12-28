#!/usr/bin/env python3
"""Phase 6 signed release, migration, recovery, and packaging conformance."""

from __future__ import annotations

import hashlib
import io
import json
import os
import re
import shutil
import stat
import subprocess
import sys
import tarfile
import tempfile
import tomllib
import unittest
from pathlib import Path
from typing import Any

import yaml
from jsonschema import Draft202012Validator, FormatChecker
from jsonschema.exceptions import ValidationError


ROOT = Path(__file__).resolve().parents[3]
SCHEMAS = ROOT / "schemas"
LATEST_PUBLISHED_VERSION = "0.9.0"
RELEASE_FIXTURE = (
    ROOT
    / f"tests/fixtures/release/versions/valid-{LATEST_PUBLISHED_VERSION}"
)
WRONG_SIGNERS = ROOT / "tests/fixtures/release/platform-signers/wrong-valid-signers.json"
DIGEST = "sha256:" + "0" * 64


def read_json(path: Path) -> dict[str, Any]:
    value = json.loads(path.read_text(encoding="utf-8"))
    if not isinstance(value, dict):
        raise AssertionError(f"expected JSON object: {path}")
    return value


def validate(schema_name: str, value: object) -> None:
    schema = read_json(SCHEMAS / schema_name)
    Draft202012Validator(
        schema,
        format_checker=FormatChecker(),
    ).validate(value)


def macos_installer_fixture(root: Path, actual_team_id: str) -> tuple[Path, Path]:
    if sys.platform == "win32":
        raise unittest.SkipTest("macOS installer fixture is unavailable on Windows")
    source = (ROOT / "scripts/install.sh").read_text(encoding="utf-8")
    installer = root / "install.sh"
    replacements = {
        "__AIGENT_HIVE_PRODUCT_VERSION__": "0.7.0",
        "__AIGENT_HIVE_PACKAGE_VERSION__": "0.7.0-test.1",
        "__AIGENT_HIVE_APPLE_TEAM_ID__": "FIXTURE123",
        "__AIGENT_HIVE_SHA256_AARCH64_APPLE_DARWIN__": "0" * 64,
        "__AIGENT_HIVE_SHA256_X86_64_APPLE_DARWIN__": "0" * 64,
        "__AIGENT_HIVE_SHA256_AARCH64_UNKNOWN_LINUX_MUSL__": "0" * 64,
        "__AIGENT_HIVE_SHA256_X86_64_UNKNOWN_LINUX_MUSL__": "0" * 64,
    }
    for marker, value in replacements.items():
        source = source.replace(marker, value)
    installer.write_text(source, encoding="utf-8")
    installer.chmod(0o755)
    commands = root / "commands"
    commands.mkdir()
    mocks = {
        "uname": """#!/bin/sh
if [ "$1" = "-s" ]; then printf 'Darwin\\n'; else printf 'arm64\\n'; fi
""",
        "curl": """#!/bin/sh
while [ "$#" -gt 0 ]; do
  if [ "$1" = "--output" ]; then shift; output=$1; fi
  shift
done
case "$output" in
  *.sha256) printf '%064d  archive\\n' 0 >"$output" ;;
  *) : >"$output" ;;
esac
""",
        "shasum": "#!/bin/sh\nprintf '%064d  artifact\\n' 0\n",
        "tar": """#!/bin/sh
case "$1" in
  -tzf) printf 'package/bin/hive\\npackage/LICENSE\\npackage/package.json\\npackage/README.md\\n' ;;
  -tvzf) printf '%s\\n%s\\n%s\\n%s\\n' '-rwxr-xr-x 0/0 1 1980-01-01 00:00 package/bin/hive' '-rw-r--r-- 0/0 1 1980-01-01 00:00 package/LICENSE' '-rw-r--r-- 0/0 1 1980-01-01 00:00 package/package.json' '-rw-r--r-- 0/0 1 1980-01-01 00:00 package/README.md' ;;
  -xzmf)
    while [ "$#" -gt 0 ]; do
      if [ "$1" = "-C" ]; then shift; destination=$1; fi
      shift
    done
    package="$destination/package"
    mkdir -p "$package/bin"
    printf '%s\\n' '#!/bin/sh' 'printf "AIgent Hive v0.7.0-test #1 · developer test build (released 2026-07-24)\\\\n"' >"$package/bin/hive"
    chmod 0755 "$package/bin/hive"
    : >"$package/LICENSE"
    ;;
esac
""",
        "codesign": f"""#!/bin/sh
case "$1" in
  -dv) printf 'TeamIdentifier={actual_team_id}\\n' >&2 ;;
esac
""",
        "install": """#!/bin/sh
for destination do :; done
if [ -n "${HIVE_STAGE_BINARY_ATTACK:-}" ]; then
  rm -f "$destination"
  ln -s "$HIVE_STAGE_BINARY_OUTSIDE" "$destination"
fi
/usr/bin/install "$@"
if [ -n "${HIVE_STAGE_RECEIPT_ATTACK:-}" ]; then
  staged_receipt="$AIGENT_HIVE_PREFIX/share/aigent-hive/.install-receipt-$PPID"
  rm -f "$staged_receipt"
  ln -s "$HIVE_STAGE_RECEIPT_OUTSIDE" "$staged_receipt"
fi
""",
        "chmod": """#!/bin/sh
if [ "$1" != "-h" ]; then exec /bin/chmod "$@"; fi
if [ "$#" -ne 3 ]; then exit 64; fi
if [ -L "$3" ]; then exit 0; fi
exec /bin/chmod "$2" "$3"
""",
        "mktemp": """#!/bin/sh
created=$(/usr/bin/mktemp "$@") || exit
case "$created" in
  */.hive-install.*)
    if [ -n "${HIVE_STAGE_BINARY_ATTACK:-}" ]; then
      rm -f "$created"
      ln -s "$HIVE_STAGE_BINARY_OUTSIDE" "$created"
    fi
    ;;
  */.install-receipt.*)
    if [ -n "${HIVE_STAGE_RECEIPT_ATTACK:-}" ]; then
      rm -f "$created"
      ln -s "$HIVE_STAGE_RECEIPT_OUTSIDE" "$created"
    fi
    ;;
esac
printf '%s\\n' "$created"
""",
        "mv": """#!/bin/sh
if [ -n "${HIVE_MV_ATTACK_CALL:-}" ]; then
  count=0
  if [ -f "$HIVE_MV_COUNT_FILE" ]; then count=$(cat "$HIVE_MV_COUNT_FILE"); fi
  count=$((count + 1))
  printf '%s\\n' "$count" >"$HIVE_MV_COUNT_FILE"
  if [ "$count" -eq "$HIVE_MV_ATTACK_CALL" ]; then
    for destination do :; done
    rm -f "$destination"
    ln -s "$HIVE_MV_OUTSIDE" "$destination"
  fi
fi
if [ "$#" -ne 3 ] || [ "$1" != "-fh" ]; then exit 64; fi
source=$2
destination=$3
if [ -L "$destination" ]; then rm -f "$destination" || exit; fi
exec /bin/mv -f "$source" "$destination"
""",
        "spctl": "#!/bin/sh\nexit 0\n",
        "stat": """#!/bin/sh
if [ "$#" -ne 3 ] || [ "$1" != "-f" ] || [ "$2" != "%Lp" ]; then exit 64; fi
python - "$3" <<'PY'
import os
import stat
import sys

print(format(stat.S_IMODE(os.lstat(sys.argv[1]).st_mode), "o"))
PY
""",
    }
    for name, contents in mocks.items():
        path = commands / name
        path.write_text(contents, encoding="utf-8")
        path.chmod(0o755)
    return installer, commands


# Stops a hung PowerShell. These two tests took 24 to over 30 seconds on GitHub Windows runners
# (runs 51988888412, 52060849470 and 52066950161): with a fresh user folder PowerShell 5.1 has no
# module cache, so its first cmdlet read every module of the runner image. Their scripts therefore
# import the two built-in modules by path, which searches nothing (OV170-430).
POWERSHELL_HANG_SECONDS = 120


class Phase6StaticContracts(unittest.TestCase):
    def test_ci_uses_risk_tiers_without_cancelling_publication(self) -> None:
        workflow = yaml.safe_load((ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8"))
        # test_ci_pipeline.py holds the exact groups; here only that a `main` run is never cancelled.
        self.assertIn(
            "${{ github.ref == 'refs/heads/main' && github.sha || github.head_ref || github.ref }}",
            workflow["concurrency"]["group"],
        )
        self.assertTrue(
            workflow["concurrency"]["cancel-in-progress"].startswith("${{ github.ref != 'refs/heads/main' && ")
        )
        jobs = workflow["jobs"]
        self.assertEqual(
            jobs["protected-merge-gate"]["name"],
            "${{ github.event_name == 'pull_request' && 'Protected merge gate' || 'Develop push gate' }}",
        )
        classify = jobs["changes"]["steps"][1]
        # test_ci_pipeline.py proves that a push selects every job and every test.
        self.assertIn('classify-changes.py --event "$GITHUB_EVENT_NAME"', classify["run"])
        self.assertEqual(jobs["rust"]["runs-on"], "ubuntu-latest")
        self.assertEqual(jobs["conformance"]["runs-on"], "ubuntu-latest")
        self.assertEqual(jobs["platform-smoke"]["strategy"]["matrix"]["os"], ["windows-latest"])
        platform_commands = "\n".join(step.get("run", "") for step in jobs["platform-smoke"]["steps"])
        for crate in ("hive-core", "hive-render", "hive-update", "hive-cli"):
            self.assertIn(f"-p {crate}", platform_commands)
        platform_runs = [step.get("run", "") for step in jobs["platform-smoke"]["steps"]]
        workspace_tests = next(
            index for index, run in enumerate(platform_runs) if run.endswith("--locked workspace")
        )
        monitor_smoke = next(
            index for index, run in enumerate(platform_runs) if "windows-monitor-ci.py" in run
        )
        self.assertLess(workspace_tests, monitor_smoke)
        self.assertEqual(
            jobs["protected-merge-gate"]["needs"],
            ["changes", "quick", "monitor", "build", "rust", "conformance", "conformance-windows", "macos", "copier",
             "platform-smoke", "platform-unit", "transfer-consume"],
        )
        self.assertIn("--require-cross-os", str(jobs["transfer-consume"]["steps"]))
        self.assertEqual(
            yaml.safe_load(
                (ROOT / ".github/workflows/release-publish.yml").read_text(
                    encoding="utf-8"
                )
            )["concurrency"]["cancel-in-progress"],
            False,
        )

    def test_publication_recovery_accepts_only_exact_candidate_packages(self) -> None:
        text = (ROOT / ".github/workflows/release-publish.yml").read_text(encoding="utf-8")
        for required in (
            "recover_published_packages:",
            "RECOVER_PUBLISHED_PACKAGES",
            'expected="sha512-$(openssl dgst -sha512 -binary "$archive" | openssl base64 -A)"',
            'actual=$(npm view "$package@$PACKAGE_VERSION" dist.integrity)',
            'test "$actual" = "$expected"',
            'npm view "$package@$PACKAGE_VERSION" version',
        ):
            with self.subTest(required=required):
                self.assertIn(required, text)

    def test_every_new_schema_is_valid_and_representative_instances_pass(self) -> None:
        names = (
            "backup-manifest.schema.json",
            "historical-builtins.schema.json",
            "historical-surfaces.schema.json",
            "major-release-confirmation.schema.json",
            "migration-table.schema.json",
            "release-bundle-manifest.schema.json",
            "release-surface-inventory.schema.json",
            "update-journal.schema.json",
            "update-state.schema.json",
        )
        for name in names:
            with self.subTest(name=name):
                Draft202012Validator.check_schema(read_json(SCHEMAS / name))

        validate(
            "historical-builtins.schema.json",
            yaml.safe_load(
                (
                    ROOT / "harness/skills/historical-builtins.yml"
                ).read_text(encoding="utf-8")
            ),
        )
        validate(
            "historical-surfaces.schema.json",
            yaml.safe_load(
                (
                    ROOT / "harness/release/historical-surfaces.yml"
                ).read_text(encoding="utf-8")
            ),
        )
        validate(
            "release-bundle-manifest.schema.json",
            read_json(RELEASE_FIXTURE / "bundle-manifest.json"),
        )
        validate(
            "migration-table.schema.json",
            read_json(RELEASE_FIXTURE / "targets/migration-table.json"),
        )
        validate(
            "release-surface-inventory.schema.json",
            read_json(
                RELEASE_FIXTURE / "targets/release-surface-inventory.json"
            ),
        )
        validate(
            "backup-manifest.schema.json",
            {
                "schema_version": 1,
                "transaction_id": "txn-" + "a" * 24,
                "source_version": "0.6.0",
                "target_version": "0.7.0",
                "created_at_unix": 1,
                "expires_at_unix": 604801,
                "tree_digest": DIGEST,
                "entries": [
                    {
                        "path": ".hive/config/harness.toml",
                        "ownership": "canonical-protected",
                        "prior_digest": DIGEST,
                        "prior_length": 1,
                        "backup_path": "files/.hive/config/harness.toml",
                    }
                ],
                "manifest_digest": DIGEST,
            },
        )
        validate(
            "update-journal.schema.json",
            {
                "schema_version": 1,
                "transaction_id": "txn-" + "a" * 24,
                "state": "prepared",
                "source_version": "0.6.0",
                "target_version": "0.7.0",
                "release_manifest_digest": DIGEST,
                "plan_digest": DIGEST,
                "backup_manifest_path": (
                    ".hive/backups/txn-" + "a" * 24 + "/backup-manifest.json"
                ),
                "changes": [
                    {
                        "path": ".hive/config/harness.toml",
                        "before_digest": DIGEST,
                        "after_digest": DIGEST,
                        "backup_path": "files/.hive/config/harness.toml",
                    }
                ],
                "next_state": {
                    "schema_version": 1,
                    "product_version": "0.7.0",
                    "release_manifest_digest": DIGEST,
                    "accepted_release": {
                        "release_version": "0.7.0",
                        "release_sequence": 7,
                        "manifest_digest": DIGEST,
                    },
                },
                "journal_digest": DIGEST,
            },
        )
        validate(
            "update-state.schema.json",
            {
                "schema_version": 1,
                "product_version": "0.7.0",
                "release_manifest_digest": DIGEST,
                "accepted_release": {
                    "release_version": "0.7.0",
                    "release_sequence": 7,
                    "manifest_digest": DIGEST,
                },
            },
        )

    def test_release_fixture_contains_public_material_only(self) -> None:
        for fixture_root in (RELEASE_FIXTURE, WRONG_SIGNERS.parent):
            for path in fixture_root.rglob("*"):
                if not path.is_file():
                    continue
                text = path.read_text(encoding="utf-8").casefold()
                self.assertNotIn("private_key", text, path)
                self.assertNotIn("secret_key", text, path)
                self.assertNotIn("signing_seed", text, path)
                self.assertNotIn("begin private key", text, path)
        wrong_signers = read_json(WRONG_SIGNERS)
        self.assertRegex(wrong_signers["macos"]["team_id"], r"^[A-Z0-9]{10}$")
        self.assertRegex(
            wrong_signers["windows"]["certificate_thumbprint"],
            r"^[0-9A-F]{40}$",
        )
        cargo = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
        self.assertIn('ed25519-dalek = { version = "=3.0.0", default-features = false }', cargo)
        update_source = "\n".join(
            path.read_text(encoding="utf-8")
            for path in sorted((ROOT / "crates/hive-update/src").glob("*.rs"))
        )
        self.assertNotIn("SigningKey", update_source)

    def test_release_workflow_separates_candidate_and_channel_publication(self) -> None:
        candidate = (ROOT / ".github/workflows/release.yml").read_text(
            encoding="utf-8"
        )
        publication = (
            ROOT / ".github/workflows/release-publish.yml"
        ).read_text(encoding="utf-8")
        candidate_workflow = yaml.safe_load(candidate)
        publication_workflow = yaml.safe_load(publication)
        self.assertEqual(
            set(candidate_workflow["jobs"]),
            {
                "public-stable-docs",
                "test-release-gate",
                "real-host-clients",
                "predecessor-recovery",
                "unix",
                "windows",
                "windows-candidate-check",
                "npm-umbrella",
                "integrity-bundle",
            },
        )
        # 2026-12-18: the Windows candidate check runs in the candidate run, for test channel
        # candidates only, and test publication verifies its run-bound receipt.
        windows_check = candidate_workflow["jobs"]["windows-candidate-check"]
        self.assertEqual(windows_check["needs"], "windows")
        self.assertEqual(windows_check["if"], "${{ inputs.channel == 'test' }}")
        self.assertNotIn("secrets.", json.dumps(windows_check))
        self.assertIn("--receipt-file", json.dumps(windows_check))
        self.assertIn("--candidate-run-id \"$RUN_ID\"", publication)
        self.assertIn("--candidate-dist dist", publication)
        self.assertEqual(set(publication_workflow["jobs"]), {"publish"})
        publication_triggers = publication_workflow.get(
            "on", publication_workflow.get(True)
        )
        self.assertIsInstance(publication_triggers, dict)
        publication_inputs = publication_triggers["workflow_dispatch"]["inputs"]
        self.assertEqual(
            publication_inputs["channel"],
            {
                "description": "Publication channel and candidate branch",
                "required": True,
                "type": "choice",
                "options": ["test", "stable"],
            },
        )
        self.assertNotIn("tuf_repository_url", publication_inputs)
        self.assertNotIn("tuf_repository_sha256", publication_inputs)
        expected_publication_environment = {
            "name": "release-publication",
            "deployment": False,
        }
        self.assertEqual(
            publication_workflow["jobs"]["publish"]["environment"],
            expected_publication_environment,
        )
        steps = publication_workflow["jobs"]["publish"]["steps"]
        app_token_index, app_token_step = next(
            (index, step)
            for index, step in enumerate(steps)
            if step.get("id") == "release-token"
        )
        self.assertEqual(
            app_token_step["uses"],
            "actions/create-github-app-token@"
            "bcd2ba49218906704ab6c1aa796996da409d3eb1",
        )
        self.assertEqual(
            app_token_step["with"],
            {
                "client-id": "${{ vars.RELEASE_APP_CLIENT_ID }}",
                "private-key": "${{ secrets.RELEASE_APP_PRIVATE_KEY }}",
                "owner": "${{ github.repository_owner }}",
                "repositories": "aigent-hive",
                "permission-contents": "write",
                "permission-workflows": "write",
            },
        )
        checkout_step = next(
            step
            for step in steps
            if step.get("uses", "").startswith("actions/checkout@")
        )
        self.assertFalse(checkout_step["with"]["persist-credentials"])
        first_publish_index = next(
            index
            for index, step in enumerate(steps)
            if step.get("name", "").startswith("Publish npm package family")
        )
        self.assertLess(app_token_index, first_publish_index)
        release_step = next(
            step
            for step in steps
            if step.get("name", "").startswith("Create annotated")
        )
        self.assertEqual(
            release_step["env"]["GH_TOKEN"],
            "${{ steps.release-token.outputs.token }}",
        )
        self.assertEqual(
            release_step["env"]["RELEASE_GIT_TOKEN"],
            "${{ steps.release-token.outputs.token }}",
        )
        self.assertIn('test -n "$RELEASE_GIT_TOKEN"', release_step["run"])
        self.assertIn("http.https://github.com/.extraheader", release_step["run"])
        for installer in ("install.sh", "install.ps1", "install.cmd"):
            self.assertEqual(
                release_step["run"].count(f"dist/{installer}"),
                2,
                msg=f"both test and stable GitHub Releases must attach {installer}",
            )
        unix_matrix = candidate_workflow["jobs"]["unix"]["strategy"]["matrix"][
            "include"
        ]
        self.assertEqual(
            {(entry["runner"], entry["target"]) for entry in unix_matrix},
            {
                ("macos-15-intel", "aarch64-apple-darwin"),
                ("macos-15-intel", "x86_64-apple-darwin"),
                ("ubuntu-24.04", "x86_64-unknown-linux-musl"),
                ("ubuntu-24.04-arm", "aarch64-unknown-linux-musl"),
            },
        )
        self.assertEqual(
            candidate_workflow["jobs"]["windows"]["runs-on"],
            "windows-2025",
        )
        candidate_triggers = candidate_workflow.get("on", candidate_workflow.get(True))
        self.assertIsInstance(candidate_triggers, dict)
        candidate_inputs = candidate_triggers["workflow_dispatch"]["inputs"]
        self.assertEqual(
            candidate_inputs["release_date"],
            {
                "description": (
                    "Exact package release date embedded in the shipped CLI (YYYY-MM-DD)"
                ),
                "required": True,
                "type": "string",
            },
        )
        for required in (
            "Release candidate",
            "macos-15-intel",
            "ubuntu-24.04",
            "ubuntu-24.04-arm",
            "windows-2025",
            "aarch64-apple-darwin",
            "x86_64-apple-darwin",
            "aarch64-unknown-linux-musl",
            "x86_64-unknown-linux-musl",
            "x86_64-pc-windows-msvc",
            "scripts/package-npm.mjs",
            "actions/attest@",
            "actions/upload-artifact@",
            "npm-umbrella",
            "expected_ref=develop",
            "expected_ref=main",
            "refs/heads/$expected_ref",
            "github.workflow_sha",
            "scripts/render-installers.py",
            "--installer-dir",
            "--product-version",
            "--package-version",
            "AIGENT_HIVE_PACKAGE_RELEASE_DATE",
            "PACKAGE_RELEASE_DATE",
            '"$PRODUCT_VERSION"-test)',
            "release-candidate.json",
            "release_date",
            "statically linked",
            "static-pie linked",
            "codesign --force --sign -",
            "Signature=adhoc",
            "TeamIdentifier=not set",
            "Get-AuthenticodeSignature",
            "SignatureStatus]::NotSigned",
            "scripts/prepare-release-integrity.py",
            "release-integrity-bundle",
            "inputs.channel == 'stable'",
        ):
            self.assertIn(required, candidate)
        for required in (
            "channel",
            "test)",
            "stable)",
            "branch=develop",
            "branch=main",
            "npm_tag=test",
            "npm_tag=latest",
            "prerelease=true",
            "prerelease=false",
            "Release candidate",
            "CANDIDATE_SHA",
            "EXPECTED_BRANCH",
            "gh attestation verify",
            "dist/install.sh",
            "dist/install.ps1",
            "dist/install.cmd",
            "npm publish",
            "--provenance",
            '--tag "$NPM_TAG"',
            "release-publication",
            'test "$PACKAGE_VERSION" = "$PRODUCT_VERSION"',
            'channel <<<"$metadata")" = "$CHANNEL"',
            "latest-before.tsv",
            "--prerelease",
            "differs from approved candidate",
            "required release notes are missing",
            'sha256sum --check --strict "$archive.sha256"',
            "checksum verification failed for $archive",
            'HIVE_INSTALL_PACKAGE_VERSION=$PACKAGE_VERSION',
            "https://unpkg.com/aigent-hive@"
            "%HIVE_INSTALL_PACKAGE_VERSION%/install.ps1",
            "gh release create",
            "git tag -a",
            "scripts/extract-release-bundle.py",
            "release-bundle.tar.gz",
            "hive.release-verified",
            "release-integrity-receipt.json",
            "accepted_release.release_sequence",
        ):
            self.assertIn(required, publication)
        for forbidden in ("bootstrap_with_token", "secrets.NPM_TOKEN", "NODE_AUTH_TOKEN"):
            self.assertNotIn(forbidden, publication)
        self.assertNotIn(
            'read -r digest name extra <"dist/$archive.sha256"',
            publication,
        )
        self.assertNotIn(
            "unpkg.com/aigent-hive@$PACKAGE_VERSION/install.ps1",
            publication,
        )
        self.assertEqual(publication.count('npm publish "./$archive"'), 1)
        self.assertNotIn('npm publish "$archive"', publication)
        self.assertNotIn('npm publish "dist/', publication)
        self.assertNotIn("npm dist-tag add", publication)
        self.assertNotIn(
            'npm dist-tag ls "$package" --json',
            publication,
        )
        for forbidden in (
            "gh release create",
            "npm publish",
            "notarytool",
            "azure/artifact-signing-action@",
            "release-signing",
            "APPLE_CERTIFICATE",
            "ARTIFACT_SIGNING",
            "gh release create",
        ):
            self.assertNotIn(forbidden, candidate)
        for forbidden in (
            "signed_tuf_repository_url",
            "TUF_PRODUCTION_ROOT_B64",
            "TUF_PRODUCTION_ROLLBACK_STATE_B64",
            "--trust-root",
            "--rollback-state",
            "HIVE_RELEASE_ROOT_JSON_BASE64",
            "platform-signing-evidence.canonical.json",
            "notarytool",
            "azure/artifact-signing-action@",
            "gh release edit",
        ):
            self.assertNotIn(forbidden, publication)
        self.assertNotIn("eval ", candidate + publication)

    def test_release_integrity_bundle_is_deterministic_and_candidate_bound(self) -> None:
        script = ROOT / "scripts/prepare-release-integrity.py"
        version = "0.9.1"
        sha = "a" * 40
        archives = (
            f"aigent-hive-{version}-aarch64-apple-darwin.tar.gz",
            f"aigent-hive-{version}-aarch64-unknown-linux-musl.tar.gz",
            f"aigent-hive-{version}-x86_64-apple-darwin.tar.gz",
            f"aigent-hive-{version}-x86_64-pc-windows-msvc.zip",
            f"aigent-hive-{version}-x86_64-unknown-linux-musl.tar.gz",
        )
        npm_archives = (
            f"aigent-hive-darwin-arm64-{version}.tgz",
            f"aigent-hive-darwin-x64-{version}.tgz",
            f"aigent-hive-linux-arm64-{version}.tgz",
            f"aigent-hive-linux-x64-{version}.tgz",
            f"aigent-hive-win32-x64-{version}.tgz",
            f"aigent-hive-{version}.tgz",
        )
        with tempfile.TemporaryDirectory(prefix="hive-release-integrity-") as temporary:
            root = Path(temporary)
            dist = root / "dist"
            dist.mkdir()
            for index, name in enumerate(archives):
                payload = f"archive-{index}\n".encode()
                (dist / name).write_bytes(payload)
                checksum = hashlib.sha256(payload).hexdigest()
                (dist / f"{name}.sha256").write_text(
                    f"{checksum}  {name}\n", encoding="ascii"
                )
            for name in npm_archives:
                with tarfile.open(dist / name, "w:gz") as archive:
                    payload = b"{}\n"
                    member = tarfile.TarInfo("package/package.json")
                    member.size = len(payload)
                    archive.addfile(member, io.BytesIO(payload))
                    if name == f"aigent-hive-{version}.tgz":
                        for installer in ("install.sh", "install.ps1", "install.cmd"):
                            installer_payload = f"{installer}\n".encode()
                            member = tarfile.TarInfo(f"package/{installer}")
                            member.size = len(installer_payload)
                            archive.addfile(member, io.BytesIO(installer_payload))
            (dist / "release-candidate.json").write_text(
                json.dumps(
                    {
                        "schema_version": 1,
                        "channel": "stable",
                        "product_version": version,
                        "package_version": version,
                        "release_date": "2026-08-12",
                        "ref": "refs/heads/main",
                        "sha": sha,
                    }
                ),
                encoding="utf-8",
            )
            base = [
                sys.executable,
                str(script),
                "--product-version",
                version,
                "--package-version",
                version,
                "--candidate-sha",
                sha,
                "--candidate-run-id",
                "12345",
                "--candidate-ref",
                "refs/heads/main",
                "--repository",
                "gvm1229/aigent-hive",
                "--dist",
                str(dist),
            ]
            outputs = (root / "one", root / "two")
            for output in outputs:
                result = subprocess.run(
                    [*base, "--output", str(output)],
                    cwd=ROOT,
                    check=False,
                    text=True,
                    capture_output=True,
                )
                self.assertEqual(result.returncode, 0, result.stderr)

            first = {
                path.relative_to(outputs[0]).as_posix(): path.read_bytes()
                for path in outputs[0].rglob("*")
                if path.is_file()
            }
            second = {
                path.relative_to(outputs[1]).as_posix(): path.read_bytes()
                for path in outputs[1].rglob("*")
                if path.is_file()
            }
            self.assertEqual(first, second)
            manifest = read_json(outputs[0] / "bundle-manifest.json")
            self.assertEqual(manifest["classification"], "bugfix")
            self.assertEqual(manifest["release_sequence"], 10)
            self.assertEqual(len(manifest["artifacts"]), 16)
            self.assertEqual(
                [artifact["path"] for artifact in manifest["artifacts"]],
                sorted(artifact["path"] for artifact in manifest["artifacts"]),
            )
            validate(
                "migration-table.schema.json",
                read_json(outputs[0] / "targets/migration-table.json"),
            )
            validate(
                "release-surface-inventory.schema.json",
                read_json(outputs[0] / "targets/release-surface-inventory.json"),
            )
            validate(
                "release-bundle-manifest.schema.json",
                manifest,
            )
            inventory = read_json(
                outputs[0] / "targets/release-surface-inventory.json"
            )
            for key in (
                "capabilities",
                "migrations",
                "ownership",
                "projections",
                "schemas",
                "skills",
                "templates",
            ):
                self.assertEqual(inventory[key], sorted(set(inventory[key])), key)
            frozen_inventory = read_json(
                ROOT
                / "harness"
                / "release"
                / version
                / "release-surface-inventory.json"
            )
            self.assertEqual(inventory, frozen_inventory)
            for relative, payload in first.items():
                self.assertNotRegex(relative.casefold(), r"(^|/)(secret|private|.*\.pem|.*\.key)")
                if relative.endswith(".json"):
                    lowered = payload.decode("utf-8").casefold()
                    self.assertNotIn("secret_key", lowered)
                    self.assertNotIn("private_key", lowered)

            tampered = dist / f"{archives[0]}.sha256"
            original = tampered.read_text(encoding="ascii")
            tampered.write_text(f"{'0' * 64}  {archives[0]}\n", encoding="ascii")
            failed = subprocess.run(
                [*base, "--output", str(root / "tampered")],
                cwd=ROOT,
                check=False,
                text=True,
                capture_output=True,
            )
            self.assertNotEqual(failed.returncode, 0)
            self.assertFalse((root / "tampered").exists())
            tampered.write_text(original, encoding="ascii")

            wrong_sha = subprocess.run(
                [
                    *("b" * 40 if value == sha else value for value in base),
                    "--output",
                    str(root / "wrong-sha"),
                ],
                cwd=ROOT,
                check=False,
                text=True,
                capture_output=True,
            )
            self.assertNotEqual(wrong_sha.returncode, 0)
            self.assertFalse((root / "wrong-sha").exists())

    def test_release_bundle_extraction_rejects_links_and_path_escape(self) -> None:
        script = ROOT / "scripts/extract-release-bundle.py"

        def make_archive(path: Path, hostile: tuple[str, str] | None = None) -> None:
            with tarfile.open(path, "w:gz") as archive:
                for name in (
                    "bundle-manifest.json",
                    "targets/migration-table.json",
                    "targets/release-surface-inventory.json",
                ):
                    payload = b"{}\n"
                    member = tarfile.TarInfo(name)
                    member.size = len(payload)
                    archive.addfile(member, io.BytesIO(payload))
                if hostile is not None:
                    kind, name = hostile
                    member = tarfile.TarInfo(name)
                    if kind == "symlink":
                        member.type = tarfile.SYMTYPE
                        member.linkname = "bundle-manifest.json"
                    else:
                        member.size = 0
                    archive.addfile(member, io.BytesIO(b""))

        with tempfile.TemporaryDirectory(prefix="hive-release-extract-") as temporary:
            root = Path(temporary)
            valid = root / "valid.tar.gz"
            make_archive(valid)
            output = root / "bundle"
            result = subprocess.run(
                [sys.executable, str(script), "--archive", str(valid), "--output", str(output)],
                cwd=ROOT,
                check=False,
                text=True,
                capture_output=True,
            )
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertTrue((output / "bundle-manifest.json").is_file())

            for label, hostile in (
                ("escape", ("file", "../outside.json")),
                ("symlink", ("symlink", "targets/link")),
                ("foreign", ("file", "other/file.json")),
            ):
                archive = root / f"{label}.tar.gz"
                make_archive(archive, hostile)
                destination = root / label
                failed = subprocess.run(
                    [
                        sys.executable,
                        str(script),
                        "--archive",
                        str(archive),
                        "--output",
                        str(destination),
                    ],
                    cwd=ROOT,
                    check=False,
                    text=True,
                    capture_output=True,
                )
                self.assertNotEqual(failed.returncode, 0, label)
                self.assertFalse(destination.exists(), label)

    def test_dispatch_inputs_are_never_interpolated_into_run_scripts(self) -> None:
        def run_scripts(value: object) -> list[str]:
            if isinstance(value, dict):
                scripts = [
                    child
                    for key, child in value.items()
                    if key == "run" and isinstance(child, str)
                ]
                return scripts + [
                    script
                    for child in value.values()
                    for script in run_scripts(child)
                ]
            if isinstance(value, list):
                return [
                    script
                    for child in value
                    for script in run_scripts(child)
                ]
            return []

        for name in (
            "release.yml",
            "release-publish.yml",
            "release-runtime.yml",
        ):
            text = (ROOT / ".github/workflows" / name).read_text(encoding="utf-8")
            workflow = yaml.safe_load(text)
            scripts = run_scripts(workflow)
            self.assertTrue(scripts)
            for script in scripts:
                self.assertNotIn("${{ inputs.", script, name)

    def test_unsigned_native_release_runtime_qualification_contract(self) -> None:
        path = ROOT / ".github/workflows/release-runtime.yml"
        text = path.read_text(encoding="utf-8")
        workflow = yaml.safe_load(text)
        self.assertIsInstance(workflow, dict)
        triggers = workflow.get("on", workflow.get(True))
        self.assertIsInstance(triggers, dict)
        self.assertIn("workflow_dispatch", triggers)
        self.assertNotIn("push", triggers)
        self.assertEqual(triggers["schedule"], [{"cron": "23 2 * * 1"}])
        self.assertEqual(workflow["permissions"], {"contents": "read"})
        self.assertEqual(
            set(workflow["jobs"]),
            {"macos", "linux", "windows", "public-test-korean", "vector"},
        )
        self.assertEqual(
            workflow["jobs"]["public-test-korean"]["uses"],
            "./.github/workflows/public-test-acceptance.yml",
        )
        macos_matrix = workflow["jobs"]["macos"]["strategy"]["matrix"]["include"]
        self.assertEqual(
            {(entry["runner"], entry["target"]) for entry in macos_matrix},
            {
                ("macos-15", "aarch64-apple-darwin"),
                ("macos-15-intel", "x86_64-apple-darwin"),
            },
        )
        linux_matrix = workflow["jobs"]["linux"]["strategy"]["matrix"]["include"]
        self.assertEqual(
            {(entry["runner"], entry["target"]) for entry in linux_matrix},
            {
                ("ubuntu-24.04", "x86_64-unknown-linux-musl"),
                ("ubuntu-24.04-arm", "aarch64-unknown-linux-musl"),
            },
        )
        self.assertEqual(workflow["jobs"]["windows"]["runs-on"], "windows-2025")
        for required in (
            "schedule:",
            'cron: "23 2 * * 1"',
            "workflow_dispatch:",
            "permissions:",
            "contents: read",
            "macos-15",
            "macos-15-intel",
            "windows-2025",
            "ubuntu-24.04-arm",
            "aarch64-apple-darwin",
            "x86_64-apple-darwin",
            "x86_64-unknown-linux-musl",
            "aarch64-unknown-linux-musl",
            "x86_64-pc-windows-msvc",
            "cargo build --release --locked",
            "GITHUB_WORKFLOW_SHA",
            "git rev-parse HEAD",
            "lipo -archs",
            "statically linked",
            "static-pie linked",
            "musl-tools",
            "0x8664",
            "expected-entries.txt",
            '"$package/LICENSE" "$package/hive" | sort',
            "Compare-Object $expected $entries",
            'Compress-Archive -Path "$package\\*"',
            '$expected = @("LICENSE", "hive.exe")',
            "if ($LASTEXITCODE -ne 0)",
            "BINARY_DIGEST",
            "ARCHIVE_DIGEST",
            "hive.user-install-dry-run-complete",
            "hive.user-install-complete",
            "hive.user-install-valid",
            "tests/fixtures/native-orchestration/agy-stub.py",
            "HIVE_TEST_HOST_LOG",
            "GITHUB_STEP_SUMMARY",
        ):
            self.assertIn(required, text)
        self.assertEqual(
            text.count(
                "actions/setup-python@"
                "5fda3b95a4ea91299a34e894583c3862153e4b97"
            ),
            4,
        )
        self.assertEqual(text.count("--host antigravity"), 9)
        self.assertEqual(text.count("--dry-run --output json"), 3)
        self.assertEqual(text.count("--apply --output json"), 3)
        self.assertEqual(text.count("--validate --output json"), 3)
        for forbidden in (
            "actions/attest",
            "id-token: write",
            "release-signing",
            "release-publication",
            "codesign",
            "notarytool",
            "artifact-signing",
            "gh release",
        ):
            self.assertNotIn(forbidden, text)

        uploads = [
            (name, step)
            for name, job in workflow["jobs"].items()
            for step in job.get("steps", [])
            if step.get("uses", "").startswith("actions/upload-artifact@")
        ]
        self.assertEqual(len(uploads), 1)
        name, upload = uploads[0]
        self.assertEqual(name, "vector")
        self.assertEqual(upload["uses"], "actions/upload-artifact@b7c566a772e6b6bfb58ed0dc250532a479d7789f")
        self.assertEqual(upload["if"], "always()")
        self.assertEqual(
            upload["with"]["path"],
            "tests/work/vector-native-*/receipt.json\ntests/results/runs/*.md\n",
        )

        agy_fixture = (ROOT / "tests/fixtures/native-orchestration/agy-stub.py").read_text(
            encoding="utf-8"
        )
        for required in (
            'arguments == ["--version"]',
            'command.startswith("plugin install ")',
            'command == "plugin uninstall aigent-hive"',
            'command == "plugin list"',
            "No imported plugins.",
        ):
            self.assertIn(required, agy_fixture)
        self.assertNotIn("subprocess", agy_fixture)

    def test_direct_installer_renderer_pins_version_and_five_artifact_digests(
        self,
    ) -> None:
        targets = {
            "aarch64-apple-darwin": "aigent-hive-darwin-arm64-0.8.0.tgz",
            "x86_64-apple-darwin": "aigent-hive-darwin-x64-0.8.0.tgz",
            "aarch64-unknown-linux-musl": "aigent-hive-linux-arm64-0.8.0.tgz",
            "x86_64-unknown-linux-musl": "aigent-hive-linux-x64-0.8.0.tgz",
            "x86_64-pc-windows-msvc": "aigent-hive-win32-x64-0.8.0.tgz",
        }
        with tempfile.TemporaryDirectory(prefix="hive-installers-") as temporary:
            root = Path(temporary)
            dist = root / "dist"
            output = root / "output"
            dist.mkdir()
            for target, name in targets.items():
                artifact = dist / name
                artifact.write_bytes(f"artifact:{target}".encode())
            subprocess.run(
                [
                    sys.executable,
                    str(ROOT / "scripts/render-installers.py"),
                    "--product-version",
                    "0.8.0",
                    "--package-version",
                    "0.8.0",
                    "--dist",
                    str(dist),
                    "--output",
                    str(output),
                ],
                cwd=ROOT,
                check=True,
            )
            shell = (output / "install.sh").read_text(encoding="utf-8")
            powershell = (output / "install.ps1").read_text(encoding="utf-8")
            cmd = (output / "install.cmd").read_text(encoding="utf-8")
            self.assertNotRegex(
                shell + powershell + cmd,
                r"__AIGENT_HIVE_[A-Z0-9_]+__",
            )
            self.assertIn("embedded_product_version='0.8.0'", shell)
            self.assertIn(
                "embedded_package_version='0.8.0'",
                shell,
            )
            self.assertIn("npm_package=linux-x64", shell)
            self.assertIn("npm_package=linux-arm64", shell)
            self.assertNotIn("$archive.sha256", shell)
            self.assertIn('[string]$Version = "0.8.0"', powershell)
            self.assertIn(
                '[string]$PackageVersion = "0.8.0"',
                powershell,
            )
            self.assertNotIn("$archive.sha256", powershell)
            self.assertIn(
                'set "HIVE_INSTALL_PACKAGE_VERSION=0.8.0"',
                cmd,
            )
            self.assertIn(
                "unpkg.com/aigent-hive@%HIVE_INSTALL_PACKAGE_VERSION%/install.ps1",
                cmd,
            )
            self.assertIn("DisableDelayedExpansion", cmd)

    def test_direct_installer_renderer_accepts_bare_test_package_version(self) -> None:
        package_version = "0.9.0-test"
        targets = {
            "aarch64-apple-darwin": f"aigent-hive-darwin-arm64-{package_version}.tgz",
            "x86_64-apple-darwin": f"aigent-hive-darwin-x64-{package_version}.tgz",
            "aarch64-unknown-linux-musl": f"aigent-hive-linux-arm64-{package_version}.tgz",
            "x86_64-unknown-linux-musl": f"aigent-hive-linux-x64-{package_version}.tgz",
            "x86_64-pc-windows-msvc": f"aigent-hive-win32-x64-{package_version}.tgz",
        }
        with tempfile.TemporaryDirectory(prefix="hive-test-installers-") as temporary:
            root = Path(temporary)
            dist = root / "dist"
            output = root / "output"
            dist.mkdir()
            for target, name in targets.items():
                (dist / name).write_bytes(f"artifact:{target}".encode())
            subprocess.run(
                [
                    sys.executable,
                    str(ROOT / "scripts/render-installers.py"),
                    "--product-version",
                    "0.9.0",
                    "--package-version",
                    package_version,
                    "--dist",
                    str(dist),
                    "--output",
                    str(output),
                ],
                cwd=ROOT,
                check=True,
            )
            shell = (output / "install.sh").read_text(encoding="utf-8")
            powershell = (output / "install.ps1").read_text(encoding="utf-8")
            self.assertIn("embedded_package_version='0.9.0-test'", shell)
            self.assertIn('[string]$PackageVersion = "0.9.0-test"', powershell)
            shell_parser = shutil.which("sh")
            if shell_parser is not None:
                subprocess.run([shell_parser, "-n", str(output / "install.sh")], check=True)

            pwsh = shutil.which("pwsh") or shutil.which("powershell")
            if pwsh is None:
                self.skipTest("PowerShell is unavailable")
            result = subprocess.run(
                [
                    pwsh,
                    "-NoLogo",
                    "-NoProfile",
                    "-NonInteractive",
                    "-File",
                    str(output / "install.ps1"),
                    "-Version",
                    "0.9.0",
                    "-PackageVersion",
                    "0.9.1-test",
                ],
                cwd=ROOT,
                check=False,
                capture_output=True,
                text=True,
                encoding="utf-8",
            )
            self.assertNotEqual(result.returncode, 0)
            self.assertIn(
                "PackageVersion must equal Version or use Version-test[.N]",
                result.stderr + result.stdout,
            )

    def test_direct_homebrew_and_winget_paths_preserve_binary_ownership(self) -> None:
        shell = (ROOT / "scripts/install.sh").read_text(encoding="utf-8")
        powershell = (ROOT / "scripts/install.ps1").read_text(encoding="utf-8")
        formula = (
            ROOT / "packaging/homebrew/aigent-hive.rb.in"
        ).read_text(encoding="utf-8")
        winget = (
            ROOT / "packaging/winget/Gvm1229.AigentHive.installer.yaml.in"
        ).read_text(encoding="utf-8")
        self.assertIn("codesign --verify --strict", shell)
        self.assertIn("spctl --assess --type execute", shell)
        self.assertIn("release archive contains an unexpected path", shell)
        self.assertIn("existing hive binary is not owned by the direct installer", shell)
        self.assertIn("Get-AuthenticodeSignature", powershell)
        self.assertIn(
            '__AIGENT_HIVE_WINDOWS_CERTIFICATE_THUMBPRINT__',
            powershell,
        )
        self.assertIn("__AIGENT_HIVE_APPLE_TEAM_ID__", shell)
        self.assertIn("__AIGENT_HIVE_SHA256_X86_64_UNKNOWN_LINUX_MUSL__", shell)
        self.assertIn("__AIGENT_HIVE_SHA256_AARCH64_UNKNOWN_LINUX_MUSL__", shell)
        self.assertNotIn("AIGENT_HIVE_MACOS_TEAM_ID", shell)
        self.assertIn("TeamIdentifier", shell)
        self.assertIn("SignerCertificate.Thumbprint", powershell)
        self.assertIn(
            "__AIGENT_HIVE_SHA256_X86_64_PC_WINDOWS_MSVC__",
            powershell,
        )
        self.assertIn("matches_hive_version", shell)
        self.assertIn("Test-HiveVersionOutput", powershell)
        # OV170-362: the check reads the JSON result and never one language's words.
        for installer in (shell, powershell):
            self.assertIn("--version --output json", installer)
            self.assertIn("hive.version", installer)
            self.assertNotIn("(released", installer)
            self.assertNotIn("developer test build", installer)
        parameter_block = re.search(
            r"(?s)^param\((.*?)\)\n\n\$ErrorActionPreference",
            powershell,
        )
        self.assertIsNotNone(parameter_block)
        self.assertNotIn("AuthorizedSigner", parameter_block.group(1))
        # OV170-463: the tar of Git can come first on PATH and reads "C:" as a remote host.
        system_tar = powershell.index('[IO.Path]::Combine([Environment]::SystemDirectory, "tar.exe")')
        self.assertLess(system_tar, powershell.index("Get-Command tar.exe"))
        self.assertNotIn("& $tarCommand", powershell)
        self.assertIn(
            "registry.npmjs.org/@aigent-hive/$npmPackage/-",
            powershell,
        )
        self.assertIn(
            "registry.npmjs.org/@aigent-hive/${npm_package}/-",
            shell,
        )
        self.assertIn(
            "existing hive binary is not owned by the direct installer",
            powershell,
        )
        self.assertIn('owner":"direct"', shell)
        self.assertIn('owner = "direct"', powershell)
        self.assertNotIn("grep -q", shell)
        self.assertIn('owned_digest=$(sha256_file "$owned_binary")', shell)
        self.assertIn('[ "$parsed_digest" = "$owned_digest" ]', shell)
        self.assertIn('verify_owned_pair "$prefix/bin/hive" "$receipt"', shell)
        self.assertIn("ensure_safe_directory_chain", shell)
        self.assertIn('ensure_safe_directory_chain "$prefix"', shell)
        self.assertIn("Compare-Object $expectedProperties $actualProperties", powershell)
        self.assertIn(
            "if ($null -eq $destinationItem -or $null -eq $receiptItem)",
            powershell,
        )
        self.assertIn("$destinationItem.PSIsContainer", powershell)
        self.assertIn("$receiptItem.PSIsContainer", powershell)
        self.assertIn("[IO.FileAttributes]::ReparsePoint", powershell)
        self.assertIn("Assert-SafeDirectoryChain", powershell)
        self.assertIn("Repair-PendingDirectInstall", powershell)
        self.assertIn("[IO.File]::Move", powershell)
        self.assertIn("[IO.File]::Replace", powershell)
        self.assertNotIn("[IO.File]::Move($Source, $Destination, $true)", powershell)
        self.assertNotIn("Move-Item", powershell)
        self.assertNotRegex(powershell, r"catch\s*\{\s*\}")
        self.assertIn("install-receipt.pending.json", powershell)
        self.assertIn("function Get-FileSha256", powershell)
        self.assertNotIn("Get-FileHash", powershell)
        self.assertIn(
            '$priorReceipt.artifact_sha256 -ne "sha256:$priorDigest"',
            powershell,
        )
        self.assertNotIn("AIGENT_HIVE_RELEASE_BASE", shell)
        self.assertNotIn("ReleaseBase", powershell)
        self.assertNotIn("$archive.sha256", shell)
        self.assertNotIn("$archive.sha256", powershell)
        self.assertIn("on_arm do", formula)
        self.assertIn("on_intel do", formula)
        self.assertIn("PortableCommandAlias: hive", winget)
        for skill in ("product-update", "project-transition"):
            text = (ROOT / f"harness/skills/{skill}/SKILL.md").read_text(
                encoding="utf-8"
            )
            self.assertIn("Homebrew", text)
            self.assertIn("WinGet", text)
            self.assertNotIn("curl ", text)

    def test_macos_installer_rejects_valid_signature_from_wrong_team(self) -> None:
        wrong_team = read_json(WRONG_SIGNERS)["macos"]["team_id"]
        self.assertRegex(wrong_team, r"^[A-Z0-9]{10}$")
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary).resolve()
            installer, commands = macos_installer_fixture(root, wrong_team)
            environment = os.environ.copy()
            environment.update(
                {
                    "AIGENT_HIVE_VERSION": "0.7.0",
                    "AIGENT_HIVE_PREFIX": str(root / "prefix"),
                    "PATH": f"{commands}{os.pathsep}{environment['PATH']}",
                }
            )
            result = subprocess.run(
                [str(installer)],
                cwd=ROOT,
                env=environment,
                check=False,
                text=True,
                capture_output=True,
            )
        self.assertEqual(result.returncode, 5, result)
        self.assertIn(
            "signed binary signer differs from the authorized release identity",
            result.stderr,
        )

    def test_macos_installer_rejects_symlinked_install_ancestors_without_external_writes(
        self,
    ) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary).resolve()
            installer, commands = macos_installer_fixture(root, "FIXTURE123")

            for scenario in ("ancestor", "prefix", "bin", "share"):
                with self.subTest(scenario=scenario):
                    case_root = root / scenario
                    case_root.mkdir()
                    outside = case_root / "outside"
                    outside.mkdir()
                    sentinel = outside / "sentinel"
                    sentinel.write_text("preserve", encoding="utf-8")
                    prefix = case_root / "prefix"
                    if scenario == "ancestor":
                        ancestor = case_root / "ancestor"
                        ancestor.symlink_to(outside, target_is_directory=True)
                        prefix = ancestor / "prefix"
                    elif scenario == "prefix":
                        prefix.symlink_to(outside, target_is_directory=True)
                    else:
                        prefix.mkdir()
                        if scenario == "bin":
                            (prefix / "bin").symlink_to(
                                outside,
                                target_is_directory=True,
                            )
                        else:
                            (prefix / "share").symlink_to(
                                outside,
                                target_is_directory=True,
                            )
                    environment = os.environ.copy()
                    environment.update(
                        {
                            "AIGENT_HIVE_VERSION": "0.7.0",
                            "AIGENT_HIVE_PREFIX": str(prefix),
                            "PATH": (
                                f"{commands}{os.pathsep}{environment['PATH']}"
                            ),
                        }
                    )
                    result = subprocess.run(
                        [str(installer)],
                        cwd=ROOT,
                        env=environment,
                        check=False,
                        text=True,
                        capture_output=True,
                    )
                    self.assertEqual(result.returncode, 3, result)
                    self.assertIn(
                        "install path contains a symlink or non-directory",
                        result.stderr,
                    )
                    self.assertEqual(
                        sentinel.read_text(encoding="utf-8"),
                        "preserve",
                    )
                    self.assertEqual(
                        sorted(path.name for path in outside.iterdir()),
                        ["sentinel"],
                    )

    def test_macos_installer_creates_owned_directories_with_mode_0755(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary).resolve()
            installer, commands = macos_installer_fixture(root, "FIXTURE123")
            prefix = root / "prefix"
            environment = os.environ.copy()
            environment.update(
                {
                    "AIGENT_HIVE_VERSION": "0.7.0",
                    "AIGENT_HIVE_PREFIX": str(prefix),
                    "PATH": f"{commands}{os.pathsep}{environment['PATH']}",
                }
            )
            result = subprocess.run(
                ["sh", "-c", 'umask 000; exec "$1"', "sh", str(installer)],
                cwd=ROOT,
                env=environment,
                check=False,
                text=True,
                capture_output=True,
            )
            self.assertEqual(result.returncode, 0, result)
            for directory in (
                prefix,
                prefix / "bin",
                prefix / "share",
                prefix / "share/aigent-hive",
            ):
                self.assertEqual(
                    stat.S_IMODE(directory.stat().st_mode),
                    0o755,
                    directory,
                )
            receipt = prefix / "share/aigent-hive/install-receipt.json"
            self.assertEqual(stat.S_IMODE(receipt.stat().st_mode), 0o644)
            self.assertEqual(stat.S_IMODE(receipt.stat().st_mode) & 0o022, 0)

    def test_shell_installer_accepts_every_language_and_refuses_other_versions(self) -> None:
        """OV170-362: with Korean settings `hive --version` is Korean, and the installer refused
        the new program and the one it replaces. The stand-in answers like an old program
        (no JSON version) or a new one."""
        def result(revision: int) -> str:
            return json.dumps({"code": "hive.version", "data": {
                "product_version": "0.7.0", "package_version": f"0.7.0-test.{revision}"}}, separators=(",", ":"))

        english = "developer test build (released 2026-07-24)"
        korean = "개발 시험판 (출시 2026-07-24)"
        cases = {
            "English sentence": (0, f"AIgent Hive v0.7.0-test #1 · {english}", ""),
            "Korean sentence": (0, f"AIgent Hive v0.7.0-test #1 · {korean}", ""),
            "Korean with JSON": (0, f"AIgent Hive v0.7.0-test #1 · {korean}", result(1)),
            "other revision": (5, f"AIgent Hive v0.7.0-test #11 · {korean}", ""),
            "other JSON revision": (5, f"AIgent Hive v0.7.0-test #1 · {english}", result(11)),
            "stable sentence": (5, "AIgent Hive v0.7.0 (released 2026-07-24)", ""),
            "no date": (5, "AIgent Hive v0.7.0-test #1 · 개발 시험판 (출시)", ""),
            "impossible date": (5, "AIgent Hive v0.7.0-test #1 · 개발 시험판 (출시 2026-13-24)", ""),
            "trailing text": (5, f"AIgent Hive v0.7.0-test #1 · {korean} extra", ""),
            "second line": (5, f"AIgent Hive v0.7.0-test #1 · {korean}\nAIgent Hive (x 2026-07-24)", ""),
        }
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary).resolve()
            installer, commands = macos_installer_fixture(root, "FIXTURE123")
            stand_in = root / "stand-in"
            stand_in.write_text("""#!/bin/sh
if [ "$*" = "--version --output json" ]; then
  if [ -z "$STAND_IN_JSON" ]; then echo '{"code":"hive.unknown-action"}'; exit 2; fi
  printf '%s\\n' "$STAND_IN_JSON"
else
  printf '%s\\n' "$STAND_IN_TEXT"
fi
""", encoding="utf-8")
            tar = commands / "tar"
            lines = tar.read_text(encoding="utf-8").splitlines(keepends=True)
            replaced = [line for line in lines if "'#!/bin/sh'" in line]
            self.assertEqual(len(replaced), 1)
            tar.write_text("".join(f'    cp "{stand_in}" "$package/bin/hive"\n' if line in replaced else line
                                   for line in lines), encoding="utf-8")
            for label, (code, text, machine) in cases.items():
                environment = {**os.environ, "AIGENT_HIVE_PREFIX": str(root / label.replace(" ", "-")),
                               "STAND_IN_TEXT": text, "STAND_IN_JSON": machine,
                               "PATH": f"{commands}{os.pathsep}{os.environ['PATH']}"}
                # The second run also checks the program it replaces.
                for attempt in ("first install", "update") if code == 0 else ("first install",):
                    with self.subTest(label=label, attempt=attempt):
                        done = subprocess.run([str(installer)], cwd=ROOT, env=environment, check=False,
                                              encoding="utf-8", capture_output=True)
                        self.assertEqual(done.returncode, code, done)
                        if code:
                            self.assertIn("signed binary version differs", done.stderr)

    def test_macos_installer_leaf_renames_do_not_follow_injected_symlinks(
        self,
    ) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary).resolve()
            installer, commands = macos_installer_fixture(root, "FIXTURE123")
            attack_calls = {
                "staged receipt to pending": 2,
                "staged binary to destination": 3,
                "pending receipt to final receipt": 4,
            }
            for label, attack_call in attack_calls.items():
                with self.subTest(label=label):
                    case_root = root / f"leaf-{attack_call}"
                    case_root.mkdir()
                    prefix = case_root / "prefix"
                    outside = case_root / "outside"
                    outside.mkdir()
                    sentinel = outside / "sentinel"
                    sentinel.write_bytes(b"preserve")
                    environment = os.environ.copy()
                    environment.update(
                        {
                            "AIGENT_HIVE_VERSION": "0.7.0",
                            "AIGENT_HIVE_PREFIX": str(prefix),
                            "HIVE_MV_ATTACK_CALL": str(attack_call),
                            "HIVE_MV_COUNT_FILE": str(case_root / "mv-count"),
                            "HIVE_MV_OUTSIDE": str(outside),
                            "PATH": (
                                f"{commands}{os.pathsep}{environment['PATH']}"
                            ),
                        }
                    )
                    result = subprocess.run(
                        [str(installer)],
                        cwd=ROOT,
                        env=environment,
                        check=False,
                        text=True,
                        capture_output=True,
                    )
                    self.assertEqual(result.returncode, 0, result)
                    self.assertEqual(sentinel.read_bytes(), b"preserve")
                    self.assertEqual(
                        sorted(path.name for path in outside.iterdir()),
                        ["sentinel"],
                    )
                    self.assertTrue((prefix / "bin/hive").is_file())
                    self.assertFalse((prefix / "bin/hive").is_symlink())
                    receipt = prefix / "share/aigent-hive/install-receipt.json"
                    self.assertTrue(receipt.is_file())
                    self.assertFalse(receipt.is_symlink())

    def test_macos_recovery_promotion_does_not_follow_injected_receipt_symlink(
        self,
    ) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary).resolve()
            installer, commands = macos_installer_fixture(root, "FIXTURE123")
            prefix = root / "prefix"
            base_environment = os.environ.copy()
            base_environment.update(
                {
                    "AIGENT_HIVE_VERSION": "0.7.0",
                    "AIGENT_HIVE_PREFIX": str(prefix),
                    "PATH": f"{commands}{os.pathsep}{base_environment['PATH']}",
                }
            )
            first = subprocess.run(
                [str(installer)],
                cwd=ROOT,
                env=base_environment,
                check=False,
                text=True,
                capture_output=True,
            )
            self.assertEqual(first.returncode, 0, first)
            receipt = prefix / "share/aigent-hive/install-receipt.json"
            pending = prefix / "share/aigent-hive/install-receipt.pending.json"
            receipt.replace(pending)
            outside = root / "outside"
            outside.mkdir()
            sentinel = outside / "sentinel"
            sentinel.write_bytes(b"preserve")
            recovery_environment = base_environment.copy()
            recovery_environment.update(
                {
                    "HIVE_MV_ATTACK_CALL": "1",
                    "HIVE_MV_COUNT_FILE": str(root / "recovery-mv-count"),
                    "HIVE_MV_OUTSIDE": str(outside),
                }
            )
            second = subprocess.run(
                [str(installer)],
                cwd=ROOT,
                env=recovery_environment,
                check=False,
                text=True,
                capture_output=True,
            )
            self.assertEqual(second.returncode, 0, second)
            self.assertEqual(sentinel.read_bytes(), b"preserve")
            self.assertEqual(
                sorted(path.name for path in outside.iterdir()),
                ["sentinel"],
            )
            self.assertTrue(receipt.is_file())
            self.assertFalse(receipt.is_symlink())

    def test_macos_installer_does_not_follow_precreated_staged_leaf_symlinks(
        self,
    ) -> None:
        for leaf in ("binary", "receipt"):
            with self.subTest(leaf=leaf), tempfile.TemporaryDirectory() as temporary:
                root = Path(temporary).resolve()
                installer, commands = macos_installer_fixture(root, "FIXTURE123")
                prefix = root / "prefix"
                outside = root / "outside"
                outside.mkdir()
                external_leaf = outside / leaf
                external_leaf.write_bytes(b"preserve")
                environment = os.environ.copy()
                environment.update(
                    {
                        "AIGENT_HIVE_VERSION": "0.7.0",
                        "AIGENT_HIVE_PREFIX": str(prefix),
                        f"HIVE_STAGE_{leaf.upper()}_ATTACK": "1",
                        f"HIVE_STAGE_{leaf.upper()}_OUTSIDE": str(external_leaf),
                        "PATH": f"{commands}{os.pathsep}{environment['PATH']}",
                    }
                )
                result = subprocess.run(
                    [str(installer)],
                    cwd=ROOT,
                    env=environment,
                    check=False,
                    text=True,
                    capture_output=True,
                )
                self.assertEqual(result.returncode, 0, result)
                self.assertEqual(external_leaf.read_bytes(), b"preserve")

    def test_windows_ownership_functions_match_powershell_5_and_7(self) -> None:
        if sys.platform != "win32":
            self.skipTest("Windows PowerShell qualification requires Windows")
        shells = [
            executable
            for executable in (
                shutil.which("powershell.exe"),
                shutil.which("pwsh.exe"),
            )
            if executable is not None
        ]
        self.assertGreaterEqual(len(shells), 1)
        command = r"""
$utilityModule = Join-Path $PSHOME (
    "Modules\Microsoft.PowerShell.Utility\Microsoft.PowerShell.Utility.psd1"
)
Import-Module $utilityModule -ErrorAction Stop
$errors = $null
$tokens = $null
$ast = [Management.Automation.Language.Parser]::ParseFile(
    $env:HIVE_INSTALLER_PATH,
    [ref]$tokens,
    [ref]$errors
)
if ($errors.Count -ne 0) { throw ($errors | Out-String) }
foreach ($name in @(
    "Test-HiveVersionOutput",
    "Test-HiveBinaryVersion",
    "Get-FileSha256",
    "Get-ValidatedDirectReceipt",
    "Assert-ExistingDirectInstall",
    "Assert-AuthorizedAuthenticodeSignature",
    "Assert-SafeDirectoryChain",
    "Repair-PendingDirectInstall",
    "Move-InstallFile"
)) {
    $function = $ast.Find(
        {
            param($node)
            $node -is [Management.Automation.Language.FunctionDefinitionAst] -and
            $node.Name -eq $name
        },
        $true
    )
    if ($null -eq $function) { throw "installer validation function missing: $name" }
    Invoke-Expression $function.Extent.Text
}
$hashProbe = Join-Path ([IO.Path]::GetTempPath()) (
    "hive-sha256-" + [Guid]::NewGuid().ToString()
)
try {
    [IO.File]::WriteAllBytes(
        $hashProbe,
        [Text.Encoding]::UTF8.GetBytes("abc")
    )
    if (
        (Get-FileSha256 -Path $hashProbe) -ne
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    ) {
        throw "module-independent SHA-256 mismatch"
    }
} finally {
    if ([IO.File]::Exists($hashProbe)) { [IO.File]::Delete($hashProbe) }
}
if (-not (Test-HiveVersionOutput `
    -Output "AIgent Hive v0.7.0 (released 2026-07-24)" `
    -ExpectedVersion "0.7.0" `
    -ExpectedPackageVersion "0.7.0"
)) {
    throw "dated version output was rejected"
}
$testVersionOutput = (
    "AIgent Hive v0.9.0-test #2 " + [char]0x00B7 +
    " developer test build (released 2026-08-06)"
)
if (-not (Test-HiveVersionOutput `
    -Output $testVersionOutput `
    -ExpectedVersion "0.9.0" `
    -ExpectedPackageVersion "0.9.0-test.2"
)) {
    throw "test package version output was rejected"
}
$korean = [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String("7Lac7Iuc"))
if (-not (Test-HiveVersionOutput `
    -Output "AIgent Hive v0.7.0 ($korean 2026-07-24)" `
    -ExpectedVersion "0.7.0" `
    -ExpectedPackageVersion "0.7.0"
)) {
    throw "Korean version output was rejected"
}
foreach ($invalidOutput in @(
    "AIgent Hive v0.7.0",
    "AIgent Hive v0.7.1 (released 2026-07-24)",
    "AIgent Hive v0.7.0 (released 2026-7-24)",
    "AIgent Hive v0.7.0 (released 2026-07-24) trailing",
    "AIgent Hive v0.7.0 (2026-07-24)",
    "AIgent Hive v0.7.0 (one) (released 2026-07-24)",
    ("AIgent Hive v0.7.0-test " + [char]0x00B7 + " developer test build (released 2026-07-24)")
)) {
    if (Test-HiveVersionOutput `
        -Output $invalidOutput `
        -ExpectedVersion "0.7.0" `
        -ExpectedPackageVersion "0.7.0"
    ) {
        throw "invalid version output was accepted: $invalidOutput"
    }
}
$wrongSignature = [pscustomobject]@{
    Status = "Valid"
    SignerCertificate = [pscustomobject]@{
        Thumbprint = $env:HIVE_WRONG_WINDOWS_THUMBPRINT
    }
}
try {
    Assert-AuthorizedAuthenticodeSignature `
        -Signature $wrongSignature `
        -AuthorizedThumbprint "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
    throw "wrong Authenticode signer was accepted"
} catch {
    if ($_.Exception.Message -eq "wrong Authenticode signer was accepted") { throw }
}
$root = Join-Path ([IO.Path]::GetTempPath()) ("hive-owner-" + [Guid]::NewGuid())
New-Item -ItemType Directory -Path $root | Out-Null
function Assert-Rejected {
    param(
        [Parameter(Mandatory = $true)]
        [scriptblock]$Operation,
        [Parameter(Mandatory = $true)]
        [string]$Label
    )
    try {
        & $Operation
        throw "$Label was accepted"
    } catch {
        if ($_.Exception.Message -eq "$Label was accepted") { throw }
    }
}
function Remove-TestJunction {
    param(
        [Parameter(Mandatory = $true)]
        [string]$Path
    )
    [IO.Directory]::Delete($Path)
}
try {
    $binary = Join-Path $root "hive.cmd"
    $receipt = Join-Path $root "install-receipt.json"
    Assert-ExistingDirectInstall -Destination $binary -ReceiptPath $receipt
    Set-Content -LiteralPath $receipt -Value "{}" -Encoding utf8
    Assert-Rejected -Label "receipt-only state" -Operation {
        Assert-ExistingDirectInstall -Destination $binary -ReceiptPath $receipt
    }
    Remove-Item -LiteralPath $receipt
    Set-Content -LiteralPath $binary -Value "not an executable" -Encoding utf8
    Assert-Rejected -Label "binary-only state" -Operation {
        Assert-ExistingDirectInstall -Destination $binary -ReceiptPath $receipt
    }
    Remove-Item -LiteralPath $binary
    New-Item -ItemType Directory -Path $binary, $receipt | Out-Null
    Assert-Rejected -Label "nonregular state" -Operation {
        Assert-ExistingDirectInstall -Destination $binary -ReceiptPath $receipt
    }
    Remove-Item -LiteralPath $binary, $receipt -Recurse -Force
    $executionMarker = Join-Path $root "ownership-probe-executed"
    $env:HIVE_EXECUTION_MARKER = $executionMarker
    Set-Content -LiteralPath $binary -Value @(
        '@echo off',
        '> "%HIVE_EXECUTION_MARKER%" echo executed',
        'echo hive 0.7.0'
    ) -Encoding ascii
    Set-Content -LiteralPath $receipt -Value "{}" -Encoding utf8
    Assert-Rejected -Label "malformed receipt" -Operation {
        Assert-ExistingDirectInstall -Destination $binary -ReceiptPath $receipt
    }
    if (Test-Path -LiteralPath $executionMarker) {
        throw "malformed receipt executed the unowned binary"
    }
    @{
        schema_version = 1
        owner = "direct"
        product = "aigent-hive"
        version = "0.7.0"
        package_version = "0.7.0-test.1"
        artifact_sha256 = "sha256:" + ("0" * 64)
    } | ConvertTo-Json -Compress | Set-Content -LiteralPath $receipt -Encoding utf8
    Assert-Rejected -Label "mismatched receipt" -Operation {
        Assert-ExistingDirectInstall -Destination $binary -ReceiptPath $receipt
    }
    if (Test-Path -LiteralPath $executionMarker) {
        throw "mismatched receipt executed the unowned binary"
    }
    Remove-Item -LiteralPath $binary, $receipt
    $targetDirectory = Join-Path $root "reparse-target"
    New-Item -ItemType Directory -Path $targetDirectory | Out-Null
    $binaryLink = New-Item `
        -ItemType Junction `
        -Path $binary `
        -Target $targetDirectory `
        -ErrorAction Stop
    if (-not ($binaryLink.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "binary junction is not a reparse point"
    }
    Set-Content -LiteralPath $receipt -Value "{}" -Encoding utf8
    Assert-Rejected -Label "binary reparse-point state" -Operation {
        Assert-ExistingDirectInstall -Destination $binary -ReceiptPath $receipt
    }
    Remove-TestJunction -Path $binary
    Remove-Item -LiteralPath $receipt -Force
    Set-Content -LiteralPath $binary -Value "not an executable" -Encoding utf8
    $receiptLink = New-Item `
        -ItemType Junction `
        -Path $receipt `
        -Target $targetDirectory `
        -ErrorAction Stop
    if (-not ($receiptLink.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "receipt junction is not a reparse point"
    }
    Assert-Rejected -Label "receipt reparse-point state" -Operation {
        Assert-ExistingDirectInstall -Destination $binary -ReceiptPath $receipt
    }
    Remove-Item -LiteralPath $binary -Force
    Remove-TestJunction -Path $receipt

    $outside = Join-Path $root "outside"
    New-Item -ItemType Directory -Path $outside | Out-Null
    $sentinel = Join-Path $outside "sentinel"
    Set-Content -LiteralPath $sentinel -Value "preserve" -Encoding utf8
    $linkedPrefix = Join-Path $root "linked-prefix"
    New-Item -ItemType Junction -Path $linkedPrefix -Target $outside | Out-Null
    Assert-Rejected -Label "prefix reparse-point ancestor" -Operation {
        Assert-SafeDirectoryChain -Path (Join-Path $linkedPrefix "bin")
    }
    if (
        (Get-Content -LiteralPath $sentinel -Raw).Trim() -ne "preserve" -or
        (@(Get-ChildItem -LiteralPath $outside -Force).Count -ne 1) -or
        ((Get-ChildItem -LiteralPath $outside -Force).Name -ne "sentinel")
    ) {
        throw "prefix reparse-point ancestor changed external state"
    }
    Remove-TestJunction -Path $linkedPrefix

    $linkedAncestor = Join-Path $root "linked-ancestor"
    New-Item -ItemType Junction -Path $linkedAncestor -Target $outside | Out-Null
    Assert-Rejected -Label "reparse point above prefix" -Operation {
        Assert-SafeDirectoryChain -Path (Join-Path $linkedAncestor "prefix\bin")
    }
    if (
        (@(Get-ChildItem -LiteralPath $outside -Force).Count -ne 1) -or
        ((Get-ChildItem -LiteralPath $outside -Force).Name -ne "sentinel")
    ) {
        throw "reparse point above prefix changed external state"
    }
    Remove-TestJunction -Path $linkedAncestor

    $safePrefix = Join-Path $root "safe-prefix"
    New-Item -ItemType Directory -Path $safePrefix | Out-Null
    $linkedBin = Join-Path $safePrefix "bin"
    New-Item -ItemType Junction -Path $linkedBin -Target $outside | Out-Null
    Assert-Rejected -Label "bin reparse-point ancestor" -Operation {
        Assert-SafeDirectoryChain -Path $linkedBin
    }
    if ((Test-Path -LiteralPath (Join-Path $outside "hive.exe"))) {
        throw "bin reparse-point ancestor changed external state"
    }
    Remove-TestJunction -Path $linkedBin

    $linkedShare = Join-Path $safePrefix "share"
    New-Item -ItemType Junction -Path $linkedShare -Target $outside | Out-Null
    Assert-Rejected -Label "share reparse-point ancestor" -Operation {
        Assert-SafeDirectoryChain -Path (Join-Path $linkedShare "aigent-hive")
    }
    if ((Test-Path -LiteralPath (Join-Path $outside "aigent-hive"))) {
        throw "share reparse-point ancestor changed external state"
    }
    Remove-TestJunction -Path $linkedShare

    foreach ($leafCase in @(
        [pscustomobject]@{ Label = "staged receipt to pending"; Replace = $false },
        [pscustomobject]@{ Label = "staged binary to destination"; Replace = $true },
        [pscustomobject]@{ Label = "pending receipt to receipt"; Replace = $true }
    )) {
        $sourceLeaf = Join-Path $safePrefix ([Guid]::NewGuid().ToString())
        Set-Content -LiteralPath $sourceLeaf -Value "owned" -Encoding utf8
        $destinationLeaf = Join-Path $safePrefix ([Guid]::NewGuid().ToString())
        New-Item -ItemType Junction -Path $destinationLeaf -Target $outside | Out-Null
        Assert-Rejected -Label $leafCase.Label -Operation {
            Move-InstallFile `
                -Source $sourceLeaf `
                -Destination $destinationLeaf `
                -Replace $leafCase.Replace
        }
        if (
            -not (Test-Path -LiteralPath $sourceLeaf) -or
            (@(Get-ChildItem -LiteralPath $outside -Force).Count -ne 1) -or
            ((Get-ChildItem -LiteralPath $outside -Force).Name -ne "sentinel")
        ) {
            throw "$($leafCase.Label) changed external state"
        }
        Remove-Item -LiteralPath $sourceLeaf -Force
        Remove-TestJunction -Path $destinationLeaf
    }

    $replaceSource = Join-Path $safePrefix "replace-source"
    $replaceDestination = Join-Path $safePrefix "replace-destination"
    [IO.File]::WriteAllText($replaceSource, "new", [Text.UTF8Encoding]::new($false))
    [IO.File]::WriteAllText($replaceDestination, "old", [Text.UTF8Encoding]::new($false))
    Move-InstallFile `
        -Source $replaceSource `
        -Destination $replaceDestination `
        -Replace $true
    if (
        (Test-Path -LiteralPath $replaceSource) -or
        [IO.File]::ReadAllText($replaceDestination) -ne "new"
    ) {
        throw "regular replacement did not preserve atomic leaf semantics"
    }

    $sameBin = Join-Path $safePrefix "same-bin\bin"
    New-Item -ItemType Directory -Path $sameBin -Force | Out-Null
    $sameImage = Join-Path $sameBin "hive.exe"
    [IO.File]::WriteAllText($sameImage, "preserve identical image")
    Assert-Rejected -Label "identical deferred source" -Operation {
        Move-InstallFile -Source $sameImage -Destination $sameImage -Replace $true -DeferredPackageVersion "0.14.0-test.1"
    }
    if ([IO.File]::ReadAllText($sameImage) -ne "preserve identical image") {
        throw "identical deferred source was removed"
    }

    $utf8Probe = Join-Path $safePrefix "utf8-probe"
    $utf8Bytes = [Text.UTF8Encoding]::new($false).GetBytes('{"schema_version":1}')
    [IO.File]::WriteAllBytes($utf8Probe, $utf8Bytes)
    $writtenBytes = [IO.File]::ReadAllBytes($utf8Probe)
    if (
        $writtenBytes.Length -ge 3 -and
        $writtenBytes[0] -eq 0xEF -and
        $writtenBytes[1] -eq 0xBB -and
        $writtenBytes[2] -eq 0xBF
    ) {
        throw "UTF-8 receipt probe contains a BOM"
    }

    $transactionRoot = Join-Path $root "transaction"
    New-Item -ItemType Directory -Path $transactionRoot | Out-Null
    $transactionBinary = Join-Path $transactionRoot "hive.exe"
    $transactionReceipt = Join-Path $transactionRoot "install-receipt.json"
    $pendingReceipt = Join-Path $transactionRoot "install-receipt.pending.json"
    Set-Content -LiteralPath $transactionBinary -Value "new binary" -Encoding utf8
    $transactionDigest = Get-FileSha256 -Path $transactionBinary
    @{
        schema_version = 1
        owner = "direct"
        product = "aigent-hive"
        version = "0.7.0"
        package_version = "0.7.0-test.1"
        artifact_sha256 = "sha256:$transactionDigest"
    } | ConvertTo-Json -Compress | Set-Content -LiteralPath $pendingReceipt -Encoding utf8
    Repair-PendingDirectInstall `
        -Destination $transactionBinary `
        -ReceiptPath $transactionReceipt `
        -PendingReceiptPath $pendingReceipt
    if (
        (Test-Path -LiteralPath $pendingReceipt) -or
        -not (Test-Path -LiteralPath $transactionReceipt)
    ) {
        throw "matching pending receipt was not promoted"
    }

    $retainedReceipt = Get-Content -LiteralPath $transactionReceipt -Raw
    @{
        schema_version = 1
        owner = "direct"
        product = "aigent-hive"
        version = "0.7.1"
        package_version = "0.7.1-test.1"
        artifact_sha256 = "sha256:" + ("0" * 64)
    } | ConvertTo-Json -Compress | Set-Content -LiteralPath $pendingReceipt -Encoding utf8
    Repair-PendingDirectInstall `
        -Destination $transactionBinary `
        -ReceiptPath $transactionReceipt `
        -PendingReceiptPath $pendingReceipt
    if (
        (Test-Path -LiteralPath $pendingReceipt) -or
        (Get-Content -LiteralPath $transactionReceipt -Raw) -ne $retainedReceipt
    ) {
        throw "valid old pair was not retained"
    }

    Set-Content -LiteralPath $pendingReceipt -Value "{}" -Encoding utf8
    Assert-Rejected -Label "malformed pending receipt" -Operation {
        Repair-PendingDirectInstall `
            -Destination $transactionBinary `
            -ReceiptPath $transactionReceipt `
            -PendingReceiptPath $pendingReceipt
    }
    Remove-Item -LiteralPath $pendingReceipt
    New-Item -ItemType Junction -Path $pendingReceipt -Target $outside | Out-Null
    Assert-Rejected -Label "pending receipt reparse point" -Operation {
        Repair-PendingDirectInstall `
            -Destination $transactionBinary `
            -ReceiptPath $transactionReceipt `
            -PendingReceiptPath $pendingReceipt
    }
    Remove-TestJunction -Path $pendingReceipt
    Remove-Item -LiteralPath $transactionReceipt
    @{
        schema_version = 1
        owner = "direct"
        product = "aigent-hive"
        version = "0.7.0"
        package_version = "0.7.0-test.1"
        artifact_sha256 = "sha256:" + ("0" * 64)
    } | ConvertTo-Json -Compress | Set-Content -LiteralPath $pendingReceipt -Encoding utf8
    Assert-Rejected -Label "mismatched pending receipt" -Operation {
        Repair-PendingDirectInstall `
            -Destination $transactionBinary `
            -ReceiptPath $transactionReceipt `
            -PendingReceiptPath $pendingReceipt
    }
} finally {
    Remove-Item -LiteralPath $root -Recurse -Force
}
"""
        environment = os.environ.copy()
        environment["HIVE_INSTALLER_PATH"] = str(ROOT / "scripts/install.ps1")
        environment["HIVE_WRONG_WINDOWS_THUMBPRINT"] = read_json(
            WRONG_SIGNERS
        )["windows"]["certificate_thumbprint"]
        for shell in shells:
            with self.subTest(shell=shell):
                result = subprocess.run(
                    [
                        shell,
                        "-NoProfile",
                        "-NonInteractive",
                        "-Command",
                        command,
                    ],
                    cwd=ROOT,
                    env=environment,
                    check=False,
                    text=True,
                    capture_output=True,
                )
                self.assertEqual(result.returncode, 0, result.stderr)

    def test_windows_installer_decodes_prior_test_build_version_and_restores_encoding(self) -> None:
        # OV170-089: a direct install of a test build prints U+00B7 in --version.
        # Under a CP437 caller the prior-ownership check refused its own install.
        if sys.platform != "win32":
            self.skipTest("native version decoding requires Windows PowerShell")
        system = Path(os.environ["SystemRoot"])
        shells = [system / "System32/WindowsPowerShell/v1.0/powershell.exe"]
        if modern := shutil.which("pwsh.exe"):
            shells.append(Path(modern))
        with tempfile.TemporaryDirectory(prefix="hive-prior-version-") as temporary:
            work = Path(temporary)
            source, binary = work / "version.cs", work / "hive.exe"
            source.write_text('''using System;
using System.Text;
public static class VersionFixture {
    public static int Main(string[] arguments) {
        string shown=Environment.GetEnvironmentVariable("HIVE_TEST_VERSION");
        if (arguments.Length==3) {
            shown=Environment.GetEnvironmentVariable("HIVE_TEST_JSON");
            if (String.IsNullOrEmpty(shown)) {
                Console.Error.WriteLine("error: unknown top-level action: --version");
                return 2;
            }
        }
        byte[] bytes=Encoding.UTF8.GetBytes(shown+"\\n");
        Console.OpenStandardOutput().Write(bytes,0,bytes.Length);
        return Int32.Parse(Environment.GetEnvironmentVariable("HIVE_TEST_EXIT"));
    }
}''', encoding="ascii")
            compiler = system / "Microsoft.NET/Framework64/v4.0.30319/csc.exe"
            subprocess.run([str(compiler), "/nologo", "/target:exe", f"/out:{binary}", str(source)],
                           capture_output=True, check=True, creationflags=subprocess.CREATE_NO_WINDOW)
            script = work / "check.ps1"
            script.write_text(r'''param([string]$Installer,[string]$Binary,[string]$Receipt)
$ErrorActionPreference='Stop'
foreach($module in @('Utility','Management')){Import-Module (Join-Path $PSHOME "Modules\Microsoft.PowerShell.$module\Microsoft.PowerShell.$module.psd1")}
$tokens=$null;$errors=$null
$ast=[Management.Automation.Language.Parser]::ParseFile($Installer,[ref]$tokens,[ref]$errors)
if($errors.Count){throw 'installer syntax differs'}
foreach($name in @('Test-HiveVersionOutput','Test-HiveBinaryVersion','Get-FileSha256','Get-ValidatedDirectReceipt','Assert-ExistingDirectInstall')){
    $function=$ast.Find({param($n) $n -is [Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -eq $name},$true)
    if($null -eq $function){throw "installer function missing: $name"}
    Invoke-Expression $function.Extent.Text
}
$digest=Get-FileSha256 -Path $Binary
@{schema_version=1;owner='direct';product='aigent-hive';version='0.17.0';package_version='0.17.0-test.20';artifact_sha256="sha256:$digest"} |
    ConvertTo-Json -Compress | Set-Content -LiteralPath $Receipt -Encoding ascii
$dot=' '+[char]0x00b7+' '
$english='developer test build (released 2026-12-16)'
$korean=[Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('6rCc67CcIOyLnO2XmO2MkCAo7Lac7IucIDIwMjYtMTItMTYp'))
$json='{"schema_version":1,"code":"hive.version","data":{"product_version":"0.17.0","package_version":"0.17.0-test.N"}}'
$cases=@(
    @('english',$true,"AIgent Hive v0.17.0-test #20$dot$english",'','0'),
    @('korean',$true,"AIgent Hive v0.17.0-test #20$dot$korean",'','0'),
    @('korean-json',$true,"AIgent Hive v0.17.0-test #20$dot$korean",$json.Replace('test.N','test.20'),'0'),
    @('different-version',$false,"AIgent Hive v0.17.0-test #19$dot$english",'','0'),
    @('different-korean-version',$false,"AIgent Hive v0.17.0-test #19$dot$korean",'','0'),
    @('different-json',$false,"AIgent Hive v0.17.0-test #20$dot$english",$json.Replace('test.N','test.19'),'0'),
    @('failed-command',$false,"AIgent Hive v0.17.0-test #20$dot$english",'','3')
)
foreach($entry in $cases) {
    $case,$valid,$env:HIVE_TEST_VERSION,$env:HIVE_TEST_JSON,$env:HIVE_TEST_EXIT=$entry
    [Console]::OutputEncoding=[Text.Encoding]::GetEncoding(437)
    $accepted=$true
    try {Assert-ExistingDirectInstall -Destination $Binary -ReceiptPath $Receipt} catch {
        if($_.Exception.Message -ne 'existing hive binary is not owned by the direct installer'){throw}
        $accepted=$false
    }
    if($accepted -ne $valid){throw ('wrong prior ownership result: '+$case)}
    if([Console]::OutputEncoding.CodePage -ne 437){throw 'caller encoding was not restored'}
}
Write-Output 'prior test-build version accepted; mismatch and exit failure refused; encoding restored'
''', encoding="ascii")
            environment = {key: os.environ[key] for key in
                           ("SystemRoot", "WINDIR", "COMSPEC", "PATHEXT", "ProgramFiles", "ProgramFiles(x86)", "ProgramW6432")
                           if key in os.environ}
            for key in ("HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "TEMP", "TMP", "CODEX_HOME"):
                environment[key] = str(work)
            environment["PATH"] = str(system / "System32")
            for shell in shells:
                with self.subTest(shell=shell.name):
                    result = subprocess.run([str(shell), "-NoProfile", "-NonInteractive", "-File", str(script),
                                             "-Installer", str(ROOT / "scripts/install.ps1"), "-Binary", str(binary),
                                             "-Receipt", str(work / "install-receipt.json")],
                                            cwd=work, env=environment, input=b"", capture_output=True,
                                            timeout=POWERSHELL_HANG_SECONDS,
                                            creationflags=subprocess.CREATE_NO_WINDOW)
                    self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                    self.assertIn(b"encoding restored", result.stdout)

    def test_windows_installer_decodes_native_version_and_restores_encoding(self) -> None:
        if sys.platform != "win32":
            self.skipTest("native version decoding requires Windows PowerShell")
        system = Path(os.environ["SystemRoot"])
        shells = [system / "System32/WindowsPowerShell/v1.0/powershell.exe"]
        if modern := shutil.which("pwsh.exe"):
            shells.append(Path(modern))
        with tempfile.TemporaryDirectory(prefix="hive-version-decoding-") as temporary:
            work = Path(temporary)
            source, binary = work / "version.cs", work / "version.exe"
            source.write_text('''using System;
using System.Text;
public static class VersionFixture {
    public static int Main(string[] arguments) {
        string shown=Environment.GetEnvironmentVariable("HIVE_TEST_VERSION");
        if (arguments.Length==3) {
            shown=Environment.GetEnvironmentVariable("HIVE_TEST_JSON");
            if (String.IsNullOrEmpty(shown)) {
                Console.Error.WriteLine("error: unknown top-level action: --version");
                return 2;
            }
        }
        byte[] bytes=Encoding.UTF8.GetBytes(shown+"\\n");
        Console.OpenStandardOutput().Write(bytes,0,bytes.Length);
        return Int32.Parse(Environment.GetEnvironmentVariable("HIVE_TEST_EXIT"));
    }
}''', encoding="ascii")
            compiler = system / "Microsoft.NET/Framework64/v4.0.30319/csc.exe"
            subprocess.run([str(compiler), "/nologo", "/target:exe", f"/out:{binary}", str(source)],
                           capture_output=True, check=True, creationflags=subprocess.CREATE_NO_WINDOW)
            script = work / "check.ps1"
            script.write_text(r'''param([string]$Installer,[string]$Binary)
$ErrorActionPreference='Stop'
foreach($module in @('Utility','Management')){Import-Module (Join-Path $PSHOME "Modules\Microsoft.PowerShell.$module\Microsoft.PowerShell.$module.psd1")}
$tokens=$null;$errors=$null
$ast=[Management.Automation.Language.Parser]::ParseFile($Installer,[ref]$tokens,[ref]$errors)
if($errors.Count){throw 'installer syntax differs'}
foreach($name in @('Test-HiveVersionOutput','Test-HiveBinaryVersion')){
    $function=$ast.Find({param($n) $n -is [Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -eq $name},$true)
    Invoke-Expression $function.Extent.Text
}
$check=$ast.Find({param($n) $n -is [Management.Automation.Language.IfStatementAst] -and
    $n.Extent.Text.Contains('Test-HiveBinaryVersion') -and
    $n.Extent.Text.Contains('signed binary version differs from requested release')},$true)
if($null -eq $check){throw 'native version check missing'}
$Version='0.14.0';$PackageVersion='0.14.0-test.2'
$dot=' '+[char]0x00b7+' '
$english='developer test build (released 2026-12-16)'
$korean=[Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('6rCc67CcIOyLnO2XmO2MkCAo7Lac7IucIDIwMjYtMTItMTYp'))
$json='{"schema_version":1,"code":"hive.version","data":{"product_version":"0.14.0","package_version":"0.14.0-test.N"}}'
$cases=@(
    @('english',$true,"AIgent Hive v0.14.0-test #2$dot$english",'','0'),
    @('korean',$true,"AIgent Hive v0.14.0-test #2$dot$korean",'','0'),
    @('korean-json',$true,"AIgent Hive v0.14.0-test #2$dot$korean",$json.Replace('test.N','test.2'),'0'),
    @('different-version',$false,"AIgent Hive v0.14.0-test #21$dot$english",'','0'),
    @('different-korean-version',$false,"AIgent Hive v0.14.0-test #21$dot$korean",'','0'),
    @('different-json',$false,"AIgent Hive v0.14.0-test #2$dot$english",$json.Replace('test.N','test.21'),'0'),
    @('failed-command',$false,"AIgent Hive v0.14.0-test #2$dot$english",'','3')
)
foreach($entry in $cases) {
    $case,$valid,$env:HIVE_TEST_VERSION,$env:HIVE_TEST_JSON,$env:HIVE_TEST_EXIT=$entry
    [Console]::OutputEncoding=[Text.Encoding]::GetEncoding(437)
    $accepted=$true
    try {Invoke-Expression $check.Extent.Text} catch {
        if($_.Exception.Message -ne 'signed binary version differs from requested release'){throw}
        $accepted=$false
    }
    if($accepted -ne $valid){throw ('wrong version result: '+$case)}
    if([Console]::OutputEncoding.CodePage -ne 437){throw 'caller encoding was not restored'}
}
Write-Output 'native UTF-8 version accepted; mismatch and exit failure refused; encoding restored'
''', encoding="ascii")
            environment = {key: os.environ[key] for key in
                           ("SystemRoot", "WINDIR", "COMSPEC", "PATHEXT", "ProgramFiles", "ProgramFiles(x86)", "ProgramW6432")
                           if key in os.environ}
            for key in ("HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "TEMP", "TMP", "CODEX_HOME"):
                environment[key] = str(work)
            environment["PATH"] = str(system / "System32")
            for shell in shells:
                with self.subTest(shell=shell.name):
                    result = subprocess.run([str(shell), "-NoProfile", "-NonInteractive", "-File", str(script),
                                             "-Installer", str(ROOT / "scripts/install.ps1"), "-Binary", str(binary)],
                                            cwd=work, env=environment, input=b"", capture_output=True,
                                            timeout=POWERSHELL_HANG_SECONDS,
                                            creationflags=subprocess.CREATE_NO_WINDOW)
                    self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                    self.assertIn(b"encoding restored", result.stdout)

    def test_windows_shell_install_boundaries_are_explicit(self) -> None:
        installer = (ROOT / "scripts/install.ps1").read_text(encoding="utf-8")
        dependency_setup = (
            ROOT / "scripts/setup-windows-dependencies.ps1"
        ).read_text(encoding="utf-8")
        guide = (
            ROOT / "docs/guides/release-update.md"
        ).read_text(encoding="utf-8")
        for forbidden in ("pwsh", "winget", "Microsoft.PowerShell"):
            self.assertNotIn(forbidden, installer)
        for required in (
            'PackageId = "Microsoft.PowerShell"',
            'PackageVersion = "7.6.4.0"',
            '[switch]$ConfirmInstall',
            'ValidateSet("user", "machine")',
            "install-required",
            "already-satisfied",
            "requalification failed",
        ):
            self.assertIn(required, dependency_setup)
        self.assertIn("powershell.exe -NoLogo -NoProfile -NonInteractive", guide)
        self.assertIn('set "HIVE_VERSION=0.9.2"', guide)
        self.assertIn('set "HIVE_PREFIX=%LOCALAPPDATA%\\AigentHive"', guide)
        self.assertIn("$env:HIVE_VERSION", guide)
        self.assertIn("$env:HIVE_PREFIX", guide)
        self.assertNotIn("pwsh -", guide)

    def test_windows_source_dependency_preview_is_non_mutating(self) -> None:
        if sys.platform != "win32":
            self.skipTest("Windows dependency setup qualification requires Windows")
        powershell = shutil.which("powershell.exe")
        self.assertIsNotNone(powershell)
        script = ROOT / "scripts/setup-windows-dependencies.ps1"
        result = subprocess.run(
            [
                powershell,
                "-NoProfile",
                "-NonInteractive",
                "-File",
                str(script),
            ],
            cwd=ROOT,
            check=False,
            text=True,
            capture_output=True,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        payload = json.loads(result.stdout)
        self.assertIn(
            payload["status"],
            {"already-satisfied", "install-required"},
        )
        self.assertFalse(payload["changed"])
        self.assertEqual(payload["package_id"], "Microsoft.PowerShell")
        self.assertEqual(payload["package_version"], "7.6.4.0")

    def test_windows_source_dependency_requires_consent_and_requalifies(
        self,
    ) -> None:
        if sys.platform != "win32":
            self.skipTest("Windows dependency setup qualification requires Windows")
        powershell = shutil.which("powershell.exe")
        self.assertIsNotNone(powershell)
        script = ROOT / "scripts/setup-windows-dependencies.ps1"

        with tempfile.TemporaryDirectory(prefix="hive-dependencies-") as temporary:
            root = Path(temporary)
            marker = root / "winget-invoked"
            fake_pwsh = root / "pwsh.cmd"
            fake_winget = root / "winget.cmd"
            fake_pwsh.write_text("@echo off\necho 7.5.0\n", encoding="ascii")
            fake_winget.write_text(
                "\n".join(
                    (
                        "@echo off",
                        '> "%HIVE_WINGET_MARKER%" echo invoked',
                        '> "%~dp0pwsh.cmd" echo @echo off',
                        '>> "%~dp0pwsh.cmd" echo echo 7.6.4',
                        "exit /b 0",
                        "",
                    )
                ),
                encoding="ascii",
            )
            environment = os.environ.copy()
            environment["PATH"] = str(root)
            environment["HIVE_WINGET_MARKER"] = str(marker)
            base_command = [
                powershell,
                "-NoProfile",
                "-NonInteractive",
                "-File",
                str(script),
            ]

            preview = subprocess.run(
                base_command,
                cwd=ROOT,
                env=environment,
                check=False,
                text=True,
                capture_output=True,
            )
            self.assertEqual(preview.returncode, 0, preview.stderr)
            self.assertEqual(
                json.loads(preview.stdout)["status"],
                "install-required",
            )
            self.assertFalse(marker.exists())

            unconfirmed = subprocess.run(
                [*base_command, "-Apply"],
                cwd=ROOT,
                env=environment,
                check=False,
                text=True,
                capture_output=True,
            )
            self.assertNotEqual(unconfirmed.returncode, 0)
            self.assertFalse(marker.exists())

            applied = subprocess.run(
                [*base_command, "-Apply", "-ConfirmInstall"],
                cwd=ROOT,
                env=environment,
                check=False,
                text=True,
                capture_output=True,
            )
            self.assertEqual(applied.returncode, 0, applied.stderr)
            payload = json.loads(applied.stdout)
            self.assertEqual(payload["status"], "installed")
            self.assertTrue(payload["changed"])
            self.assertEqual(payload["detected_version"], "7.6.4")
            self.assertTrue(marker.is_file())

    def test_cmd_delegation_preserves_special_prefix_and_child_exit(self) -> None:
        if sys.platform != "win32":
            self.skipTest("cmd.exe delegation qualification requires Windows")
        cmd = shutil.which("cmd.exe")
        self.assertIsNotNone(cmd)
        with tempfile.TemporaryDirectory(prefix="hive cmd ") as temporary:
            root = Path(temporary)
            prefix = root / "prefix % value!"
            result_path = root / "result.txt"
            environment = os.environ.copy()
            environment["HIVE_PREFIX"] = str(prefix)
            environment["HIVE_RESULT"] = str(result_path)
            command = (
                'powershell.exe -NoLogo -NoProfile -NonInteractive '
                '-Command "[IO.File]::WriteAllText('
                "$env:HIVE_RESULT,$env:HIVE_PREFIX,"
                "[Text.UTF8Encoding]::new($false)); exit 23\""
            )
            command_line = f'"{cmd}" /D /V:OFF /C {command}'
            result = subprocess.run(
                command_line,
                cwd=ROOT,
                env=environment,
                check=False,
                text=True,
                capture_output=True,
            )
            self.assertEqual(result.returncode, 23, result.stderr)
            self.assertEqual(result_path.read_text(encoding="utf-8"), str(prefix))

    def test_release_shell_entrypoints_are_executable_and_reject_bad_versions(self) -> None:
        if sys.platform == "win32":
            self.skipTest("POSIX shell entrypoint checks are unavailable on Windows")
        for relative in ("scripts/check-release-version.sh", "scripts/install.sh"):
            path = ROOT / relative
            self.assertTrue(os.access(path, os.X_OK), relative)
        release_gate = subprocess.run(
            [str(ROOT / "scripts/check-release-version.sh"), "01.0.0"],
            cwd=ROOT,
            check=False,
            text=True,
            capture_output=True,
        )
        self.assertEqual(release_gate.returncode, 2)
        self.assertIn("exact X.Y.Z", release_gate.stderr)
        environment = os.environ.copy()
        environment["AIGENT_HIVE_VERSION"] = "01.0.0"
        environment["AIGENT_HIVE_PACKAGE_VERSION"] = "01.0.0-test.1"
        installer = subprocess.run(
            [str(ROOT / "scripts/install.sh")],
            cwd=ROOT,
            env=environment,
            check=False,
            text=True,
            capture_output=True,
        )
        self.assertEqual(installer.returncode, 2)
        self.assertIn("exact X.Y.Z", installer.stderr)

    def test_source_product_version_surfaces_match(self) -> None:
        cargo = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
        version = re.search(
            r"\[workspace\.package\]\s+version = \"([^\"]+)\"",
            cargo,
        )
        self.assertIsNotNone(version)
        source_version = version.group(1)
        harness = (
            ROOT / "harness/template/.hive/config/harness.toml.jinja"
        ).read_text(encoding="utf-8")
        self.assertIn(f'harness_version = "{source_version}"', harness)
        self.assertIn(
            f'source_release_version = "{source_version}"',
            harness,
        )
        self.assertIn(
            f"- 제품 버전: `{source_version}`",
            (ROOT / "docs/state/CURRENT.md").read_text(encoding="utf-8"),
        )
        lock = tomllib.loads((ROOT / "Cargo.lock").read_text(encoding="utf-8"))
        hive_packages = [
            package
            for package in lock["package"]
            if package["name"].startswith("hive-")
        ]
        self.assertTrue(hive_packages)
        self.assertTrue(
            all(package["version"] == source_version for package in hive_packages)
        )

    def test_latest_published_fixture_matches_immutable_0_9_surface(self) -> None:
        self.assertEqual(LATEST_PUBLISHED_VERSION, "0.9.0")
        manifest = read_json(RELEASE_FIXTURE / "bundle-manifest.json")
        migration = read_json(RELEASE_FIXTURE / "targets/migration-table.json")
        inventory = read_json(
            RELEASE_FIXTURE / "targets/release-surface-inventory.json"
        )
        self.assertEqual(manifest["release_version"], LATEST_PUBLISHED_VERSION)
        self.assertEqual(migration["target_version"], LATEST_PUBLISHED_VERSION)
        self.assertEqual(inventory["product_version"], LATEST_PUBLISHED_VERSION)

        registry = yaml.safe_load(
            (ROOT / "harness/release/historical-surfaces.yml").read_text(
                encoding="utf-8"
            )
        )
        published = [
            release
            for release in registry["releases"]
            if release["product_version"] == LATEST_PUBLISHED_VERSION
        ]
        self.assertEqual(published, [inventory])


class Phase6CliContracts(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        configured = os.environ.get("HIVE_BIN")
        if configured:
            cls.binary = Path(configured).resolve()
            return
        subprocess.run(
            ["cargo", "build", "--quiet", "--locked", "--bin", "hive"],
            cwd=ROOT,
            check=True,
        )
        cls.binary = ROOT / "target/debug" / (
            "hive.exe" if os.name == "nt" else "hive"
        )

    def invoke(self, *arguments: str) -> tuple[subprocess.CompletedProcess[str], dict[str, Any]]:
        process = subprocess.run(
            [str(self.binary), *arguments],
            cwd=ROOT,
            check=False,
            text=True,
            capture_output=True,
        )
        value = json.loads(process.stdout)
        validate("action-result.schema.json", value)
        self.assertEqual(process.returncode, value["exit_code"])
        return process, value

    def test_release_verify_uses_the_local_integrity_manifest(self) -> None:
        process, result = self.invoke(
            "release",
            "verify",
            "--bundle",
            str(RELEASE_FIXTURE),
            "--output",
            "json",
        )
        self.assertEqual(process.returncode, 0)
        self.assertEqual(result["status"], "success")
        self.assertEqual(
            result["data"]["accepted_release"]["release_version"],
            LATEST_PUBLISHED_VERSION,
        )
        self.assertEqual(result["changed_paths"], [])

        process = subprocess.run(
            [
                str(self.binary),
                "release",
                "verify",
                "--bundle",
                str(RELEASE_FIXTURE),
                "--trust-root",
                "metadata/root.json",
                "--output",
                "json",
            ],
            cwd=ROOT,
            check=False,
            text=True,
            capture_output=True,
        )
        self.assertNotEqual(process.returncode, 0)
        self.assertIn("unknown release option: --trust-root", process.stderr)

    def test_update_parser_refuses_partial_and_conflicting_authority(self) -> None:
        process, result = self.invoke(
            "update",
            "--target",
            str(ROOT),
            "--dry-run",
            "--output",
            "json",
        )
        self.assertEqual(process.returncode, 2)
        self.assertEqual(result["code"], "hive.update-invalid-input")
        process, result = self.invoke(
            "update",
            "--target",
            str(ROOT),
            "--recover",
            "--exact-major-target",
            "1.0.0",
            "--output",
            "json",
        )
        self.assertEqual(process.returncode, 2)
        self.assertEqual(result["changed_paths"], [])


class Issue407InstallShRepro(unittest.TestCase):
    """Reproductions for #407 defects 22 and 24. Marked expectedFailure until fixed."""

    # #407 결함 22: install.sh의 mktemp 이름(`.`으로 끝나는 접두사)도 CLEANUP_TARGETS에 있어야
    # Hades가 macOS/Linux 잔여물을 정리함.
    def test_issue_407_defect_22_install_sh_staging_names_have_cleanup_targets(self) -> None:
        registry = (ROOT / "crates/hive-core/src/state_registry.rs").read_text(encoding="utf-8")
        body = registry.split("pub const CLEANUP_TARGETS", 1)[1].split("];", 1)[0]
        prefixes = re.findall(
            r'target\(\s*Base::(?:InstallPrefix|TempDir)\s*,\s*(?:"[^"]*"|[A-Z_]+)\s*,\s*"([^"]+)"',
            body,
        )
        self.assertTrue(prefixes)
        installer = (ROOT / "scripts/install.sh").read_text(encoding="utf-8")
        templates = re.findall(r'mktemp (?:-d )?"[^"]*/([^"/]+)"', installer)
        self.assertEqual(len(templates), 3, templates)
        uncovered = [
            template
            for template in templates
            if not any(template.replace("XXXXXX", "a1B2c3").startswith(p) for p in prefixes)
        ]
        self.assertEqual(uncovered, [], f"cleanup prefixes: {prefixes}")

    # #407 결함 24: setgid(2755) 부모 아래에서 `mkdir -m 0755`가 2755 폴더를 만들어도
    # install.sh가 특수 비트를 지우고 755 검사를 통과해야 함(Linux 전용).
    def test_issue_407_defect_24_prefix_under_setgid_parent_is_created(self) -> None:
        if not sys.platform.startswith("linux"):
            raise unittest.SkipTest("setgid directory inheritance is reproduced on Linux only")
        source = (ROOT / "scripts/install.sh").read_text(encoding="utf-8")
        functions = []
        for name in ("directory_mode", "ensure_safe_directory_chain"):
            match = re.search(rf"^{name}\(\) {{\n.*?^}}\n", source, re.MULTILINE | re.DOTALL)
            self.assertIsNotNone(match, name)
            functions.append(match.group(0))
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            shared = root / "shared"
            shared.mkdir()
            os.chmod(shared, 0o2755)
            if not os.stat(shared).st_mode & stat.S_ISGID:
                raise unittest.SkipTest("this file system does not keep the setgid bit")
            script = root / "chain.sh"
            script.write_text(
                "operating_system=Linux\n"
                + "".join(functions)
                + 'ensure_safe_directory_chain "$1"\n',
                encoding="utf-8",
            )
            process = subprocess.run(
                ["sh", str(script), str(shared / "prefix" / "bin")],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(process.returncode, 0, process.stderr)
            self.assertTrue((shared / "prefix" / "bin").is_dir())


if __name__ == "__main__":
    unittest.main()
