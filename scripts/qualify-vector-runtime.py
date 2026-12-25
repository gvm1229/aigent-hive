#!/usr/bin/env python3
"""Explicitly consented, disposable native-vector acceptance; no provider calls.

This is not a performance gate. Each platform runs real pinned packages and embeddings.
The ordinary conformance suite tests this runner without downloading models.
"""
from __future__ import annotations

import argparse
from contextlib import closing
import hashlib
import json
import os
from pathlib import Path
import platform
import signal
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import time
import zipfile

ROOT = Path(__file__).resolve().parents[1]


def digest(path: Path) -> str:
    if path.is_symlink() or not path.is_file():
        raise ValueError("qualification refuses a linked or non-regular evidence file")
    return hashlib.sha256(path.read_bytes()).hexdigest()


def write_json(path: Path, value: object) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(value, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")


def snapshot(paths: list[Path]) -> dict[str, str]:
    return {str(path): digest(path) for path in paths}


def tree_snapshot(root: Path) -> dict[str, str]:
    return {str(path.relative_to(root)): digest(path) if path.is_file() else "directory"
            for path in root.rglob("*")}


def validate_fixture_bundle_entries(names: list[str]) -> None:
    expected = {"manifest.json", "manifest-sha256.txt", "data/.hive/portable/collections.json",
                "data/.hive/portable/collections/user-root/suppression.yml",
                *(f"data/.hive/portable/collections/user-root/Wiki/vector-example-{number}.md" for number in range(8))}
    if len(names) != len(expected) or set(names) != expected:
        raise ValueError("fixture bundle contains missing, duplicate, or non-canonical entries")


def stop_cli_tree(process: subprocess.Popen) -> None:
    """Stop only this live qualification CLI and its observed descendants on timeout."""
    if process.poll() is not None:
        return
    try:
        if os.name == "nt":
            result = subprocess.run(["taskkill", "/PID", str(process.pid), "/T", "/F"],
                                    capture_output=True, timeout=15)
            if result.returncode and process.poll() is None:
                raise RuntimeError("cannot terminate owned CLI process tree")
        else:
            # Freeze this parent first so it cannot launch another helper during enumeration.
            # Model helpers use threads, not independent descendant-spawning services.
            os.kill(process.pid, signal.SIGSTOP)
            result = subprocess.run(["ps", "-axo", "pid=,ppid="], capture_output=True, text=True,
                                    timeout=10, check=True)
            children: dict[int, list[int]] = {}
            for line in result.stdout.splitlines():
                child, parent = map(int, line.split())
                children.setdefault(parent, []).append(child)
            owned = [process.pid]
            for parent in owned:
                owned.extend(child for child in children.get(parent, []) if child not in owned)
            for child in reversed(owned[1:]):
                try:
                    os.kill(child, signal.SIGKILL)
                except ProcessLookupError:
                    pass
    finally:
        if process.poll() is None:
            process.kill()
        process.wait(timeout=10)


def consumer_fixture(target: Path) -> list[Path]:
    config = target / ".hive/config/user-setup.yml"
    write_json(config, {
        "schema_version": 1, "interface_language": "en",
        "wiki": {"enabled": True, "language": "both"},
        "profile": {"id": "web-developer"}, "persona": {"id": "balanced"},
        "selected_hosts": ["codex"], "skills": {"mode": "individual", "selected": ["setup-hive"]},
        "usage_monitor": {"enabled": False, "threshold_remaining_percent": 20, "codexbar_fallback_enabled": False},
    })
    write_json(target / ".hive/knowledge/suppression.yml", {"schema_version": 1, "entries": []})
    raw = target / ".hive/knowledge/Raw"
    raw.mkdir(parents=True)
    wiki = target / ".hive/knowledge/Wiki"
    wiki.mkdir()
    protected = [config]
    for number in range(8):
        identity = f"vector-example-{number}"
        body = (f"Reference DOC-{number:03d}. A local search index can be rebuilt from original Markdown. "
                "Similar meanings can be found across languages. The original documents remain unchanged.\n")
        metadata = {
            "schema_version": 1, "id": identity, "kind": "concept",
            "summary": f"Disposable semantic search example {number}", "tags": ["search"], "aliases": [identity],
            "sources": ["raw:.hive/knowledge/Raw/source-id/" + "0" * 64 + ".md#sha256:" + "0" * 64],
            "links": [], "contradictions": [], "status": "active",
            "created_at": "2026-08-28T00:00:00Z", "updated_at": "2026-08-28T00:00:00Z",
        }
        page = wiki / f"{identity}.md"
        page.write_text("---\n" + json.dumps(metadata) + "\n---\n\n" + body, encoding="utf-8")
        protected.append(page)
    return protected


def shared_batch_fixture(work: Path) -> tuple[Path, list[str], list[Path]]:
    """Three small canonical roots; no reused installation or private collection."""
    user = work / "batch-user"
    protected = consumer_fixture(user)
    entries = [{"collection_id":"user-root", "kind":"user-root", "state":"attached",
                "aliases":[], "local_locator":str(user), "default_visibility":"shared"}]
    for number in range(2):
        target = work / f"batch-collection-{number}"
        protected.extend(consumer_fixture(target))
        identity = "collection-" + hashlib.sha256(f"native-vector-batch-{number}".encode()).hexdigest()
        entries.append({"collection_id":identity, "kind":"directory", "state":"attached",
                        "aliases":[f"batch-{number}"], "local_locator":str(target), "default_visibility":"shared"})
    registry = user / ".hive/config/collections.yml"
    write_json(registry, {"schema_version":1, "collections":sorted(entries, key=lambda row: row["collection_id"])})
    return user, [row["collection_id"] for row in entries], [*protected, registry]


def validate_shared_window(data: dict, scopes: dict[str, str], embedded: dict[str, int]) -> dict[str, dict]:
    rows = data["scopes"]
    if not data["complete"] or data["failed"] or len(rows) != len(scopes):
        raise ValueError("shared window did not complete the exact requested inventory")
    found = {}
    for row in rows:
        selector = row["selector"]
        identity = selector.get("partition", {}).get("collection_id")
        if identity not in scopes or identity in found or row["scope_id"] != scopes[identity]:
            raise ValueError("shared window returned a duplicate or unrequested identity")
        if selector != {"kind":"collection", "partition":{"collection_id":identity, "visibility":"shared"}}:
            raise ValueError("shared window changed a selector")
        result = row["result"]
        if row["state"] != "complete" or not result["complete"] or result["chunks"] != 8 or result["embedded"] != embedded[identity]:
            raise ValueError("shared window returned an incomplete or incorrect partition")
        found[identity] = result
    return found


class WindowsChildObserver:
    """Native ownership observation without WMI or collecting process command lines."""
    def __init__(self):
        import ctypes as c
        from ctypes import wintypes as w
        self.c, self.w = c, w
        class Entry(c.Structure):
            _fields_ = [("size",w.DWORD),("usage",w.DWORD),("pid",w.DWORD),("heap",c.c_size_t),
                        ("module",w.DWORD),("threads",w.DWORD),("parent",w.DWORD),("priority",w.LONG),
                        ("flags",w.DWORD),("name",w.WCHAR*260)]
        class Memory(c.Structure):
            _fields_ = [("size",w.DWORD),("faults",w.DWORD), *[(name,c.c_size_t) for name in
                        ("peak_working","working","peak_paged","paged","peak_nonpaged","nonpaged","pagefile","peak_pagefile")]]
        self.Entry, self.Memory = Entry, Memory
        self.api = api = c.WinDLL("kernel32", use_last_error=True)
        signatures = {
            "CreateToolhelp32Snapshot":([w.DWORD,w.DWORD],w.HANDLE),
            "Process32FirstW":([w.HANDLE,c.POINTER(Entry)],w.BOOL),
            "Process32NextW":([w.HANDLE,c.POINTER(Entry)],w.BOOL),
            "OpenProcess":([w.DWORD,w.BOOL,w.DWORD],w.HANDLE),
            "QueryFullProcessImageNameW":([w.HANDLE,w.DWORD,w.LPWSTR,c.POINTER(w.DWORD)],w.BOOL),
            "K32GetProcessMemoryInfo":([w.HANDLE,c.POINTER(Memory),w.DWORD],w.BOOL),
            "WaitForSingleObject":([w.HANDLE,w.DWORD],w.DWORD),
            "TerminateProcess":([w.HANDLE,w.UINT],w.BOOL),
            "CloseHandle":([w.HANDLE],w.BOOL),
        }
        for name, (arguments, result) in signatures.items():
            function = getattr(api,name)
            function.argtypes, function.restype = arguments, result

    def children(self, parent_pid):
        snapshot = self.api.CreateToolhelp32Snapshot(2,0)
        if not snapshot or snapshot == self.c.c_void_p(-1).value:
            raise OSError("cannot enumerate native processes")
        try:
            entry = self.Entry()
            entry.size = self.c.sizeof(entry)
            found = set()
            ready = self.api.Process32FirstW(snapshot,self.c.byref(entry))
            while ready:
                if entry.parent == parent_pid:
                    found.add(int(entry.pid))
                ready = self.api.Process32NextW(snapshot,self.c.byref(entry))
            if self.c.get_last_error() != 18:
                raise OSError("native process enumeration failed")
            return found
        finally:
            self.api.CloseHandle(snapshot)

    def live(self, handle):
        result = self.api.WaitForSingleObject(handle,0)
        if result not in (0,258):
            raise OSError("cannot inspect native child lifetime")
        return result == 258

    def image(self, handle):
        value, length = self.c.create_unicode_buffer(32768), self.w.DWORD(32768)
        if not self.api.QueryFullProcessImageNameW(handle,0,value,self.c.byref(length)):
            code = self.c.get_last_error()
            raise OSError(f"cannot inspect native child image (Win32 {code})")
        return value.value

    def memory(self, handle):
        value = self.Memory()
        value.size = self.c.sizeof(value)
        if not self.api.K32GetProcessMemoryInfo(handle,self.c.byref(value),value.size):
            raise OSError("cannot inspect native child memory")
        return int(value.working)

    def capture(self, parent, python, staging):
        if parent.poll() is not None:
            return None
        for pid in self.children(parent.pid):
            candidate = self.api.OpenProcess(0x00101001,False,pid)
            if not candidate:
                if self.c.get_last_error() == 87:
                    continue  # The enumerated child exited before it could be opened.
                raise OSError("cannot open observed native child")
            transferred = False
            try:
                if not self.live(candidate):
                    continue
                image, memory = self.image(candidate), self.memory(candidate)
                if not os.path.samefile(image,python) or memory <= 128*1024*1024:
                    continue
                if not staging.is_file() or staging.is_symlink():
                    continue
                # A live held handle and a second parent inventory prevent PID reuse.
                if pid not in self.children(parent.pid) or parent.poll() is not None or not self.live(candidate):
                    continue
                result = candidate, {"child_pid":pid,"child_rss":memory,"fresh_staging_observed":True,"approved_python_image":True}
                transferred = True
                return result
            except OSError:
                # During process teardown Windows can deny image/memory queries before
                # the held handle becomes signaled. Only proven exit permits a skip;
                # a still-live or uninspectable handle remains a qualification failure.
                if self.api.WaitForSingleObject(candidate,100) == 0:
                    continue
                raise
            finally:
                if not transferred:
                    self.api.CloseHandle(candidate)
        return None


def require_live_windows_child(api, handle):
    if api.WaitForSingleObject(handle, 0) != 258:  # WAIT_TIMEOUT: still running.
        raise RuntimeError("native child already exited; cancellation is inconclusive")


def diagnose_source_worker(source: Path) -> dict:
    """One synthetic replay, never acceptance or a retry of the failed CLI operation."""
    control = json.loads((source / ".agents/work/vector-control/runtime.json").read_text("utf-8"))["current"]
    root = source / ".agents/work/vector/runtimes" / control["id"]
    helper = root / "vector_helper.py"
    if digest(helper) != digest(ROOT / "crates/hive-cli/src/vector_helper.py"):
        raise ValueError("diagnostic requires the unchanged qualified helper")
    index = source / ".agents/work/source-wiki/index.sqlite3"
    with closing(sqlite3.connect(index.as_uri() + "?mode=ro", uri=True)) as connection:
        rows = connection.execute("SELECT path,content_hash,title,body FROM pages WHERE language='en' ORDER BY path").fetchall()
        manifest = connection.execute("SELECT value FROM meta WHERE key='logical_digest'").fetchone()[0]
    if len(rows) != 81:
        raise ValueError("diagnostic requires the frozen 81-page source fixture")
    scopes = root.parent.parent / "scopes"
    identity = hashlib.sha256(b"qualification-worker-diagnostic").hexdigest()
    scope = scopes / identity
    scope.mkdir()  # Refuse reuse; the failed CLI's staging and control remain untouched.
    request = {"schema_version":1, "action":"build", "runtime":str(root),
               "database":str(scope / "staging.sqlite3"), "expected_database_digest":None,
               "chunks":[dict(zip(("chunk_id","digest","title","text"), row)) for row in rows],
               "contract_digest":control["contract_digest"], "manifest_digest":manifest,
               "workers":1, "max_seconds":1}
    environment = {key:os.environ[key] for key in ("SYSTEMROOT","WINDIR","COMSPEC","LANG","LC_ALL") if key in os.environ}
    environment.update({key:str(root / "tmp") for key in ("TEMP","TMP","TMPDIR")})
    guard = (ROOT / "crates/hive-cli/src/vector_parent.py").read_text("utf-8")
    code = guard + f"\n_hive_bind_parent({os.getpid()})\n_hive_run_verified_file({str(helper)!r}, {digest(helper)!r})"
    process = subprocess.Popen([control["python"],"-I","-S","-B","-c",code],
                               stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=environment)
    try:
        stdout, stderr = process.communicate(json.dumps(request).encode("utf-8"), timeout=90)
    except subprocess.TimeoutExpired:
        stop_cli_tree(process)
        process.communicate(timeout=10)
        return {"status":"timeout", "limit":"diagnostic only; original qualification remains failed"}
    try:
        value = json.loads(stdout)
    except (ValueError, UnicodeDecodeError):
        value = {}
    names = {"Exception","MemoryError","ValueError","RuntimeError","ImportError","ModuleNotFoundError",
             "OperationalError","FileNotFoundError","PermissionError","KeyError","TypeError","AttributeError",
             "IndexError","OSError","DatabaseError","IntegrityError","OverflowError","Fail","InvalidArgument",
             "NoSuchFile","RuntimeException","InvalidProtobuf","NotImplemented","AssertionError","SystemError"}
    return {"exit_code":process.returncode, "success_json":value.get("status") == "success",
            "error_type":value.get("error_type") if value.get("error_type") in names else "unknown",
            "stdout_bytes":len(stdout), "stderr_bytes":len(stderr), "helper_sha256":digest(helper),
            "limit":"diagnostic only; original qualification remains failed"}


def cleanup_windows_cancellation(parent, handle, api, record, save):
    try:
        if parent.poll() is None:
            stop_cli_tree(parent)
            parent.communicate(timeout=10)
    finally:
        try:
            if handle:
                try:
                    if api.WaitForSingleObject(handle, 0) != 0:
                        record["cleanup_required"] = True
                        if not api.TerminateProcess(handle, 130) or api.WaitForSingleObject(handle, 5000) != 0:
                            raise RuntimeError("verified native child cleanup failed")
                finally:
                    api.CloseHandle(handle)
        finally:
            save()


class Qualification:
    def __init__(self, binary: Path, work: Path):
        self.binary = binary
        self.work = work
        self.report = {
            "schema_version": 1, "platform": platform.platform(), "machine": platform.machine(),
            "python": sys.version, "binary_sha256": digest(binary),
            "purpose": "native functional acceptance, not scale or latency qualification",
            "status": "running", "calls": [],
        }

    def save(self) -> None:
        write_json(self.work / "receipt.json", self.report)

    def call(self, *args: str, expect_failure: bool = False) -> dict:
        started = time.perf_counter()
        record = {"arguments": list(args)}
        self.report["calls"].append(record)
        try:
            timeout = 1000 if args[:3] in (("knowledge", "vector", "enable"), ("source-wiki", "vector", "enable")) else 150
            process = subprocess.Popen([str(self.binary), *args, "--output", "json"],
                                       stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, encoding="utf-8")
            try:
                stdout, _stderr = process.communicate(timeout=timeout)
            except subprocess.TimeoutExpired:
                stop_cli_tree(process)
                process.communicate(timeout=10)
                raise
            record.update(exit_code=process.returncode, result=json.loads(stdout))
            if (process.returncode == 0) == expect_failure:
                raise RuntimeError(f"unexpected result for {args[:3]}: {record['result']}")
            return record["result"].get("data", {})
        except subprocess.TimeoutExpired as error:
            record["error"] = "CLI timeout; result is not acceptance evidence"
            raise RuntimeError(record["error"]) from error
        finally:
            record["elapsed_seconds"] = time.perf_counter() - started
            self.save()

    def run(self) -> None:
        # Exercise the reported Windows DLL-path regression in the real native lane.
        target = self.work / ("consumer" + "x" * max(0, 125 - len(str(self.work / "consumer"))))
        protected = consumer_fixture(target)
        self.call("knowledge", "refresh", "--user-root", str(target))
        # First FTS preparation may normalize registry representation. Vector preservation
        # starts after that ordinary preparation, not before its documented serialization.
        protected += [target / ".hive/config/collections.yml", target / ".hive/index/hive.sqlite3"]
        before = snapshot(protected)
        scope = ["--user-root", str(target), "--target", str(target),
                 "--collection", "user-root", "--visibility", "shared"]
        query = ["knowledge", "retrieve", "--user-root", str(target), "--target", str(target),
                 "--scope", "collection:user-root", "--query", "원본 문서를 바꾸지 않고 검색 색인을 다시 만들기",
                 "--top-k", "5", "--byte-budget", "16384"]
        plain = self.call(*query)
        absent = self.call(*query, "--mode", "semantic")
        assert absent["search"]["used"] == ["fts"]
        python = str(Path(sys.executable).resolve())
        before_preview = tree_snapshot(target)
        preview = self.call("knowledge", "vector", "preview", *scope, "--python", python)
        assert tree_snapshot(target) == before_preview
        before_consent = tree_snapshot(target)
        self.call("knowledge", "vector", "enable", *scope, "--python", python,
                  "--consent-digest", "sha256:" + "0" * 64, expect_failure=True)
        assert tree_snapshot(target) == before_consent
        self.call("knowledge", "vector", "enable", *scope, "--python", python,
                  "--consent-digest", preview["consent_digest"])
        assert not any(path.is_file() for path in (target / ".hive/index/vector/work").rglob("*"))
        for _ in range(10):
            built = self.call("knowledge", "vector", "rebuild", *scope,
                              "--max-seconds", "10", "--workers", "2")
            if built["complete"]:
                break
        else:
            raise RuntimeError("bounded fixture did not complete within ten rebuild calls")
        assert built["chunks"] == 8
        assert not built["cleanup_pending"]
        assert not list((target / ".hive/index/vector/scopes").rglob("staging.sqlite3"))
        ready = self.call("knowledge", "vector", "status", *scope)
        assert ready["runtime_verified"] and ready["index_ready"]
        found = self.call(*query, "--mode", "semantic")
        assert found["search"]["used"] == ["fts", "vector"] and found["hits"]
        assert all(hit["visibility"] == "shared" for hit in found["hits"])
        unchanged = self.call("knowledge", "vector", "rebuild", *scope, "--max-seconds", "10", "--workers", "2")
        assert unchanged["complete"] and unchanged["embedded"] == 0
        assert unchanged["database_digest"] == built["database_digest"]
        assert unchanged["snapshot_id"] != built["snapshot_id"]
        controls = list((target / ".hive/config/vector-state").glob("scope-*.json"))
        assert len(controls) == 1
        before_rollback = json.loads(controls[0].read_bytes())
        assert before_rollback["active"]["id"] == unchanged["snapshot_id"]
        assert before_rollback["previous"]["id"] == built["snapshot_id"]
        self.call("knowledge", "vector", "rollback", *scope)
        after_rollback = json.loads(controls[0].read_bytes())
        assert after_rollback["active"] == before_rollback["previous"]
        assert after_rollback["previous"] == before_rollback["active"]
        assert self.call(*query, "--mode", "semantic")["search"]["used"] == ["fts", "vector"]
        fresh = self.call("knowledge", "vector", "rebuild", *scope, "--rebuild-mode", "fresh", "--max-seconds", "10", "--workers", "2")
        assert fresh["complete"] and fresh["embedded"] == 8 and not fresh["cleanup_pending"]
        assert not list((target / ".hive/index/vector/scopes").rglob("staging.sqlite3"))
        assert not list((target / ".hive/index/vector/scopes").rglob("quarantine-*"))
        control = json.loads(controls[0].read_bytes())
        runtimes = target / ".hive/index/vector/runtimes"
        # Discover the worker only inside the exact approved runtime, never in another scope.
        workers = list(runtimes.rglob("vector_helper.py"))
        assert len(workers) == 1
        worker = workers[0]
        original = worker.read_bytes()
        try:
            worker.write_bytes(original + b"\n# deliberate corruption in disposable acceptance\n")
            assert self.call(*query, "--mode", "semantic")["search"]["used"] == ["fts"]
        finally:
            worker.write_bytes(original)
        assert self.call(*query, "--mode", "semantic")["search"]["used"] == ["fts", "vector"]
        self.call("knowledge", "vector", "disable", *scope)
        disabled = self.call(*query, "--mode", "semantic")
        assert disabled["search"]["used"] == ["fts"]
        assert self.call(*query) == plain
        assert snapshot(protected) == before
        self.portability(target)
        self.shared_vectors()
        self.source_vectors()
        assert digest(self.binary) == self.report["binary_sha256"]
        self.report.update(status="passed", protected_bytes_preserved=True, chunks=8,
                           runtime_id=control["runtime"]["id"],
                           proven=["missing fallback", "exact consent", "native embedding and sqlite-vec", "semantic citations",
                                   "unchanged reuse", "rollback", "corruption fallback", "disable", "FTS preservation",
                                   "bundle excludes vector artifacts", "fresh-root import and vector rebuild", "shared vector windows", "source vector lifecycle"],
                           not_proven=["50k performance", "private/confidential isolation", "parent cancellation", "public package identity"])
        if self.report.get("windows_native_cancellation", {}).get("status") == "passed":
            self.report["proven"].append("assigned Windows native worker cancellation and trusted recovery")
            self.report["not_proven"].remove("parent cancellation")
            self.report["not_proven"] += ["Unix native-model parent cancellation", "atomic process creation and Job assignment"]
        self.save()

    def portability(self, source: Path) -> None:
        before = tree_snapshot(source)
        destination = self.work / "imported-user"
        bundle = self.work / "canonical.hivekb"
        assert list((source / ".hive/index/vector").rglob("*.sqlite3"))
        exported = self.call("knowledge", "transfer", "export", "--apply", "--user-root", str(source), "--scope", "global", "--bundle", str(bundle))
        with zipfile.ZipFile(bundle) as archive:
            names = archive.namelist()
            validate_fixture_bundle_entries(names)
            self.report["bundle_entries"] = names
        config = destination / ".hive/config/user-setup.yml"
        config.parent.mkdir(parents=True)
        shutil.copyfile(source / ".hive/config/user-setup.yml", config)
        preference = destination / ".hive/config/user-feature-answers.yml"
        preference.write_text('schema_version: 1\nvector_search: "yes"\nintroduced_in: "0.10.0"\n', encoding="utf-8", newline="\n")
        preference_before = preference.read_bytes()
        dry_before = tree_snapshot(destination)
        inspected = self.call("knowledge", "transfer", "import", "--user-root", str(destination), "--bundle", str(bundle), "--preview")
        assert tree_snapshot(destination) == dry_before
        imported = self.call("knowledge", "transfer", "import", "--user-root", str(destination), "--bundle", str(bundle), "--apply",
                             "--expected-sha256", exported["archive_sha256"], "--preview-digest", inspected["transfer_preview_digest"])
        transfer = imported["transfer"]
        assert transfer["complete"] and imported["vector_rebuild"]["state"] == "question-required"
        wiki = destination / ".hive/knowledge/Wiki"
        assert tree_snapshot(source / ".hive/knowledge/Wiki") == tree_snapshot(wiki)
        assert not (destination / ".hive/index/vector").exists()
        assert not (destination / ".hive/config/vector-state").exists()
        scope = ["--user-root", str(destination), "--target", str(destination), "--collection", "user-root", "--visibility", "shared"]
        query = ["knowledge", "retrieve", "--user-root", str(destination), "--target", str(destination),
                 "--scope", "collection:user-root", "--query", "원본 문서를 보존하며 비슷한 뜻 찾기",
                 "--top-k", "5", "--byte-budget", "16384"]
        fts = self.call(*query)
        assert self.call(*query, "--mode", "semantic")["search"]["used"] == ["fts"]
        protected = [config, destination / ".hive/config/collections.yml", destination / ".hive/index/hive.sqlite3", *wiki.glob("*.md")]
        imported_before = snapshot(protected)
        python = str(Path(sys.executable).resolve())
        preview = self.call("knowledge", "vector", "preview", *scope, "--python", python)
        self.call("knowledge", "vector", "enable", *scope, "--python", python, "--consent-digest", preview["consent_digest"])
        decision = self.call("knowledge", "transfer", "vector", "--user-root", str(destination), "--id", transfer["id"],
                             "--receipt-digest", transfer["receipt_digest"], "--answer", "yes")
        for _ in range(10):
            if decision["vector_state"] == "complete":
                break
            decision = self.call("knowledge", "transfer", "vector", "--user-root", str(destination), "--id", transfer["id"],
                                 "--receipt-digest", decision["receipt_digest"], "--answer", "yes")
        assert decision["complete"] and decision["vector_state"] == "complete", decision
        reused = self.call("knowledge", "transfer", "vector", "--user-root", str(destination), "--id", transfer["id"],
                           "--receipt-digest", decision["receipt_digest"], "--answer", "yes")
        assert reused["vector_state"] == "complete" and all(item.get("reused") for item in reused["vector"]["scopes"])
        assert preference.read_bytes() == preference_before
        assert self.call(*query, "--mode", "semantic")["search"]["used"] == ["fts", "vector"]
        self.call("knowledge", "vector", "disable", *scope)
        assert self.call(*query) == fts
        assert snapshot(protected) == imported_before
        assert tree_snapshot(source) == before
        self.report["portability"] = {"imported_wiki_byte_equal": True, "vector_artifacts_imported": 0, "fresh_embedded": 8,
                                      "scope": "fresh local root, not another physical computer"}

    def shared_vectors(self) -> None:
        user, identities, protected = shared_batch_fixture(self.work)
        self.call("knowledge", "refresh", "--user-root", str(user))
        protected.append(user / ".hive/index/hive.sqlite3")
        before = snapshot(protected)
        common = ["--user-root", str(user), "--target", str(user), "--visibility", "shared"]
        python = str(Path(sys.executable).resolve())
        runtimes, scopes = [], {}
        for identity in identities:
            scope = [*common, "--collection", identity]
            preview = self.call("knowledge", "vector", "preview", *scope, "--python", python)
            enabled = self.call("knowledge", "vector", "enable", *scope, "--python", python, "--consent-digest", preview["consent_digest"])
            runtimes.append(enabled["runtime"])
            scopes[identity] = preview["scope_id"]
        assert len(set(runtimes)) == 1
        listing = ["knowledge", "vector", "rebuild", *common, "--collections", json.dumps(identities), "--max-seconds", "60", "--workers", "2"]
        first = self.call(*listing)
        initial = validate_shared_window(first, scopes, {identity:8 for identity in identities})
        unchanged = self.call(*listing)
        repeated = validate_shared_window(unchanged, scopes, {identity:0 for identity in identities})
        assert all(initial[identity]["database_digest"] == repeated[identity]["database_digest"] for identity in identities)
        assert snapshot(protected) == before
        page = user / ".hive/knowledge/Wiki/vector-example-0.md"
        page.write_bytes(page.read_bytes() + b"\nOne intentional synthetic incremental update.\n")
        changed = snapshot(protected)
        assert [path for path in before if before[path] != changed[path]] == [str(page)]
        self.call("knowledge", "refresh", "--user-root", str(user))
        expected = snapshot(protected)
        assert all(expected[path] == changed[path] for path in changed if path != str(user / ".hive/index/hive.sqlite3"))
        incremental = self.call(*listing)
        validate_shared_window(incremental, scopes, {identity:int(identity == "user-root") for identity in identities})
        assert snapshot(protected) == expected
        query = self.call("knowledge", "retrieve", "--user-root", str(user), "--target", str(user),
                          "--scope", "global", "--query", "original Markdown search index", "--mode", "semantic")
        assert query["search"]["used"] == ["fts", "vector"] and query["hits"]
        assert snapshot(protected) == expected
        self.report["shared_vectors"] = {"collections":3, "chunks":24, "incremental_embedded":1, "canonical_and_fts_preserved":True}

    def source_rebuild(self, scope: list[str], *, fresh: bool = False) -> tuple[dict, bool]:
        observed = False
        for attempt in range(8):
            options = ["--max-seconds", "1" if attempt == 0 else "10", "--workers", "1" if attempt == 0 else "2"]
            if fresh and attempt == 0:
                options += ["--rebuild-mode", "fresh"]
            built = self.call("source-wiki", "vector", "rebuild", *scope, *options)
            if built["complete"]:
                return built, observed
            observed = True
            assert self.call("source-wiki", "vector", "status", *scope)["checkpoint_available"]
        raise RuntimeError("source fixture exceeded eight bounded rebuild attempts")

    def source_cancel_windows(self, source: Path, scope: list[str], preview: dict, enabled: dict, initial: dict) -> None:
        if os.name != "nt":
            return
        observer = WindowsChildObserver()
        api = observer.api
        control = source / ".agents/work/vector-control" / ("scope-"+preview["scope_id"]+".json")
        before = control.read_bytes()
        staging = source / ".agents/work/vector/scopes" / preview["scope_id"] / "staging.sqlite3"
        assert not staging.exists() and not staging.is_symlink(), "cancellation requires clean initial staging"
        handle = None
        record = {"status":"running"}
        self.report["windows_native_cancellation"] = record
        parent = subprocess.Popen([str(self.binary),"source-wiki","vector","rebuild",*scope,
                                   "--max-seconds","60","--workers","1","--rebuild-mode","fresh","--output","json"],
                                  stdout=subprocess.PIPE,stderr=subprocess.PIPE)
        try:
            record["parent_pid"] = parent.pid
            self.save()
            deadline = time.monotonic()+30
            while parent.poll() is None and time.monotonic() < deadline:
                observed = observer.capture(parent,Path(sys.executable).resolve(),staging)
                if observed is not None:
                    handle, details = observed
                    record.update(details)
                    self.save()
                    break
                time.sleep(.05)
            if not handle:
                raise RuntimeError("no live native worker observed; cancellation remains unverified")
            assert control.read_bytes() == before, "publication already finished; cancellation is inconclusive"
            require_live_windows_child(api, handle)
            parent.kill()
            parent.wait(timeout=5)
            record.update(parent_exit=parent.returncode, child_terminated=api.WaitForSingleObject(handle,5000) == 0)
            self.save()
            assert record["child_terminated"], "native worker survived owning CLI death"
            parent.communicate(timeout=10)
            record["output_pipes_closed"] = True
            assert control.read_bytes() == before
            recovered, _ = self.source_rebuild(scope)
            assert recovered["complete"] and recovered["embedded"] == 0
            assert recovered["database_digest"] == initial["database_digest"]
            record.update(status="passed", active_preserved=True, recovered_embedded=0,
                          limit="assigned live Windows Python child and new staging; no command-line helper SHA, spawn-to-assignment or inference-phase observation")
        except Exception:
            record["status"] = "failed"
            raise
        finally:
            cleanup_windows_cancellation(parent, handle, api, record, self.save)

    def source_vectors(self) -> None:
        path = ROOT / "scripts/qualify-source-graph.py"
        graph = {"__name__": "source_graph_fixture", "__file__": str(path)}
        # Execute the exact current source bytes without writing __pycache__ outside the fixture.
        exec(compile(path.read_bytes(), str(path), "exec"), graph)
        source = self.work / "source"
        graph["frozen_source"](ROOT, source)
        self.call("source-wiki", "index", "--target", str(source))
        protected = [path for path in source.rglob("*") if path.is_file()]
        before = snapshot(protected)
        scope = ["--target", str(source), "--language", "en"]
        query = ["source-wiki", "vector", "query", *scope, "--query", "canonical Markdown derived search index", "--top-k", "5"]
        missing = self.call(*query)
        assert missing["search"]["used"] == ["fts"]
        python = str(Path(sys.executable).resolve())
        preview = self.call("source-wiki", "vector", "preview", *scope, "--python", python)
        enabled = self.call("source-wiki", "vector", "enable", *scope, "--python", python, "--consent-digest", preview["consent_digest"])
        try:
            built, resumed = self.source_rebuild(scope)
        except Exception:
            try:
                self.report["source_worker_diagnostic"] = diagnose_source_worker(source)
            except Exception as error:
                self.report["source_worker_diagnostic"] = {"status":"unavailable", "error_type":type(error).__name__}
            self.save()
            raise
        assert built["complete"] and built["chunks"] == 81
        assert self.call("source-wiki", "vector", "status", *scope)["index_ready"]
        found = self.call(*query)
        assert found["search"]["used"] == ["fts", "vector"] and found["hits"]
        assert all(hit["path"].startswith("docs/facts/en/") for hit in found["hits"])
        self.source_cancel_windows(source, scope, preview, enabled, built)
        repetitions = []
        for _ in range(2):
            rebuilt, observed = self.source_rebuild(scope, fresh=True)
            assert rebuilt["complete"] and rebuilt["chunks"] == 81
            assert self.call(*query)["search"]["used"] == ["fts", "vector"]
            repetitions.append({"complete":True, "resume_observed":observed})
        self.call("source-wiki", "vector", "disable", *scope)
        assert self.call(*query) == missing
        assert snapshot(protected) == before and not (source / ".hive").exists()
        initial = {str(path.relative_to(source)) for path in protected}
        created = [name for name, value in tree_snapshot(source).items() if value != "directory" and name not in initial]
        assert all(name.replace("\\", "/").startswith((".agents/work/vector/", ".agents/work/vector-control/")) for name in created)
        self.report["source_vectors"] = {"chunks": 81, "facts_revision": graph["CORPUS_FACTS_REVISION"], "canonical_and_fts_preserved": True,
                                         "initial_resume_observed":resumed, "fresh_repetitions":repetitions,
                                         "limit":"observed bounded resume only; not forced process death or proof that the earlier macOS failure cannot recur"}


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--hive", required=True, type=Path)
    parser.add_argument("--authorize-install", action="store_true",
                        help="approve exact previews only in a newly created disposable fixture")
    args = parser.parse_args()
    if sys.flags.optimize:
        parser.error("optimized Python disables acceptance assertions; run without -O or PYTHONOPTIMIZE")
    if not args.authorize_install:
        parser.error("explicit --authorize-install is required; no network or fixture mutation performed")
    binary = args.hive.resolve(strict=True)
    if not binary.is_file() or args.hive.is_symlink():
        parser.error("--hive must be an existing regular executable")
    work_root = ROOT / "tests/work"
    work_root.mkdir(parents=True, exist_ok=True)
    work = Path(tempfile.mkdtemp(prefix="vector-native-", dir=work_root))
    qualification = Qualification(binary, work)
    qualification.report["source_commit"] = subprocess.check_output(
        ["git", "rev-parse", "HEAD"], cwd=ROOT, text=True
    ).strip()
    qualification.report["source_worktree_dirty"] = bool(subprocess.check_output(
        ["git", "status", "--porcelain"], cwd=ROOT, text=True
    ).strip())
    try:
        qualification.run()
    except Exception as error:
        qualification.report.update(status="failed", error=str(error))
        qualification.save()
        print(json.dumps({"status": "failed", "receipt": str(work / "receipt.json"), "error": str(error)}), flush=True)
        return 1
    print(json.dumps({"status": "passed", "receipt": str(work / "receipt.json")}), flush=True)
    return 0


if __name__ == "__main__":
    from isolated_home import run_script

    raise SystemExit(run_script(main))
