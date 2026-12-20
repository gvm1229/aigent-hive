"""Stale-state helpers for the update matrix (OV170-088 3.7, OV170-089 5.1).

Pure byte/text transforms are unit-tested in tests/conformance/release/test_update_matrix.py.
Each `apply_*` function changes only files inside one disposable cell root and returns either
None (applied) or the exact reason the state does not exist for that old version.
"""

from __future__ import annotations

import hashlib
import json
import os
from pathlib import Path

import yaml

# Setup progress record locations, newest first. 0.14.0 moved the user record into
# setup-progress/ and started binding it to a directory identity (target_id).
PROGRESS_PATHS = (".hive/config/setup-progress/user.yml", ".hive/config/user-setup-progress.yml")


def find_progress(user_root: Path) -> Path | None:
    for relative in PROGRESS_PATHS:
        path = user_root / relative
        if path.is_file():
            return path
    return None


def tamper_target_id(value: str) -> str:
    """A different value of the same shape: what a changed device or inode number produces."""
    if not value:
        raise ValueError("empty target_id")
    prefix, _, digest = value.rpartition(":")
    body = digest or value
    flipped = "".join("0123456789abcdef"[(int(c, 16) + 1) % 16] if c in "0123456789abcdef" else c
                      for c in body)
    if flipped == body:
        flipped = body[::-1] + "0"
    return f"{prefix}:{flipped}" if prefix else flipped


def tamper_progress(document: dict) -> dict | None:
    """Copy with binding.target_id changed, or None when the record has no identity binding."""
    binding = document.get("binding")
    if not isinstance(binding, dict) or not isinstance(binding.get("target_id"), str):
        return None
    changed = dict(document)
    changed["binding"] = {**binding, "target_id": tamper_target_id(binding["target_id"])}
    return changed


def complete_progress(document: dict) -> dict | None:
    """Copy left in the completed phase with no answers, as seen on the 0.15.2 macOS report
    (OV170-088 section 4); None when the record format has no phase."""
    if "phase" not in document:
        return None
    changed = dict(document)
    changed["phase"] = "complete"
    if "answers" in changed:
        changed["answers"] = {}
    return changed


def to_crlf(data: bytes) -> bytes:
    """LF to CRLF for a text checkout with core.autocrlf=true; existing CRLF stays single."""
    return data.replace(b"\r\n", b"\n").replace(b"\n", b"\r\n")


def is_text(data: bytes) -> bool:
    if b"\0" in data:
        return False
    try:
        data.decode("utf-8")
    except UnicodeDecodeError:
        return False
    return True


def kill_delays(elapsed_seconds: float) -> list[float]:
    """Three kill points spread over one measured write run: early, middle, late."""
    base = max(elapsed_seconds, 0.3)
    return [round(base * fraction, 3) for fraction in (0.2, 0.5, 0.8)]


def rewrite_progress(user_root: Path, transform) -> str | None:
    path = find_progress(user_root)
    if path is None:
        return "this version left no setup progress record"
    document = yaml.safe_load(path.read_text(encoding="utf-8"))
    if not isinstance(document, dict):
        return "setup progress record is not a mapping"
    changed = transform(document)
    if changed is None:
        return f"{path.relative_to(user_root).as_posix()} has no field this state changes"
    path.write_text(yaml.safe_dump(changed, sort_keys=False, allow_unicode=True), encoding="utf-8")
    return None


def apply_crlf(project: Path) -> str | None:
    changed = 0
    for path in sorted(project.rglob("*")):
        if path.is_symlink() or not path.is_file() or ".git" in path.relative_to(project).parts:
            continue
        data = path.read_bytes()
        if is_text(data) and b"\n" in data:
            converted = to_crlf(data)
            if converted != data:
                path.write_bytes(converted)
                changed += 1
    return None if changed else "project has no LF text file"


def development_ledger(document: dict, product_version: str) -> dict | None:
    """Copy of a project base ledger as a pre-release development build of `product_version`
    wrote it: that product version, no `package_version`, the digest recomputed (OV170-099).
    None when the document is not a base ledger."""
    if not isinstance(document.get("files"), list) or "ledger_digest" not in document:
        return None
    changed = {key: value for key, value in document.items()
               if key not in {"ledger_digest", "package_version"}}
    changed["product_version"] = product_version
    changed["ledger_digest"] = "sha256:" + hashlib.sha256(canonical_json(changed)).hexdigest()
    return changed


def canonical_json(value) -> bytes:
    """RFC 8785 bytes for the ledger shapes Hive writes (strings, integers, lists, objects)."""
    return json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(",", ":")).encode("utf-8")


def apply_dev_ledger_done(user_root: Path, project: Path, product_version: str) -> str | None:
    """The 0.17.0-test.15/16 state found on a real PC: a registered project still in the old
    structure whose base ledger came from a 0.17.0 development build, under a done marker that
    recorded no project. The ledger keeps the older release's inventory the cell's project was
    set up with, so it differs from what this binary renders (OV170-100). The update must
    convert the project and leave only the new structure."""
    ledger_path = project / ".hive/config/project-base.json"
    if not ledger_path.is_file():
        return "project has no old base ledger file (already in the 0.17.0 structure)"
    document = json.loads(ledger_path.read_bytes())
    if document.get("product_version") == product_version:
        # OV170-100: the real ledger listed an older inventory than this binary renders. A seed
        # made from this product's own ledger matches the binary and misses that case.
        return "project base is already this product's; the seed needs an older release's inventory"
    changed = development_ledger(document, product_version)
    if changed is None:
        return "project base file is not a base ledger"
    ledger_path.write_bytes(canonical_json(changed) + b"\n")
    for name in ("project.toml", "project.lock"):
        (project / ".hive" / name).unlink(missing_ok=True)
    done = user_root / ".hive/migrations" / f"{product_version}.done"
    done.parent.mkdir(parents=True, exist_ok=True)
    done.write_text(json.dumps({"schema_version": 1, "version": product_version, "projects_migrated": 0}) + "\n",
                    encoding="utf-8")
    return None


def apply_host_removed(fake_bin: Path, program: str = "agy") -> str | None:
    """Delete the launchers of one host stand-in (`agy`, `codex` or `claude`)."""
    removed = [p for p in fake_bin.iterdir() if p.name.split(".")[0] == program]
    for path in removed:
        path.unlink()
    return None if removed else "host stand-in was not installed"


class HostLock:
    """Hold one host file open with no sharing, as a running Windows host app does."""

    def __init__(self, path: Path):
        self.path = path
        self.handle = None

    def __enter__(self):
        if os.name != "nt":
            raise OSError("mandatory file locks exist only on Windows")
        import ctypes
        from ctypes import wintypes

        kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
        kernel32.CreateFileW.restype = wintypes.HANDLE
        kernel32.CreateFileW.argtypes = [wintypes.LPCWSTR, wintypes.DWORD, wintypes.DWORD, wintypes.LPVOID,
                                         wintypes.DWORD, wintypes.DWORD, wintypes.HANDLE]
        generic_read, open_existing, no_share = 0x80000000, 3, 0
        handle = kernel32.CreateFileW(str(self.path), generic_read, no_share, None, open_existing, 0, None)
        if handle in (None, wintypes.HANDLE(-1).value):
            raise OSError(ctypes.get_last_error(), f"cannot lock {self.path}")
        self.handle = handle
        self._close = kernel32.CloseHandle
        return self

    def __exit__(self, *exc):
        if self.handle is not None:
            self._close(self.handle)
            self.handle = None
        return False
