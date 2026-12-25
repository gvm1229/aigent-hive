"""The cloud knowledge tables and functions on a real, disposable Postgres (OV170-273, OV170-278).

Every shared check runs once with the Supabase rights and once with the Neon rights.

The Linux CI image contains Postgres, so a missing server fails there instead of skipping.
Elsewhere set HIVE_TEST_POSTGRES_BIN to a folder with initdb, pg_ctl and psql.
"""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import threading
import unittest

ROOT = Path(__file__).resolve().parents[3]
CLOUD = ROOT / "crates/hive-cli/src/knowledge/cloud"
# The MongoDB program and the Hive side of it answer the same file in their Rust tests (SB-54).
CASES = ROOT / "tests/fixtures/cloud/same-results.json"
SUFFIX = ".exe" if os.name == "nt" else ""
# Supabase creates these roles and grants new objects in `public` to them by default.
SUPABASE_ROLES = """
create role anon nologin;
create role authenticated nologin;
create role service_role nologin bypassrls;
grant usage on schema public to anon, authenticated, service_role;
alter default privileges in schema public grant all on tables to anon, authenticated, service_role;
alter default privileges in schema public grant all on functions to anon, authenticated, service_role;
"""


def server_programs() -> Path | None:
    chosen = os.environ.get("HIVE_TEST_POSTGRES_BIN")
    folders = [Path(chosen)] if chosen else sorted(Path("/usr/lib/postgresql").glob("*/bin"), reverse=True)
    return next((folder for folder in folders if (folder / f"initdb{SUFFIX}").is_file()), None)


PROGRAMS = server_programs()
NO_SERVER = "no Postgres server programs; set HIVE_TEST_POSTGRES_BIN"
MUST_RUN = sys.platform.startswith("linux") and os.environ.get("CI") == "true"


def quoted(value: object) -> str:
    return "'" + (value if isinstance(value, str) else json.dumps(value, ensure_ascii=False)).replace("'", "''") + "'"


def change(path: str, base: int = 0, content: str = "x", deleted: bool = False) -> dict:
    return {"path": path, "collection_id": "user-root", "content": content, "sha256": "sha256:x",
            "base_version": base, "deleted": deleted, "computer_id": "computer-1"}


class DatabaseServer(unittest.TestCase):
    provider = "supabase"
    caller = "service_role"

    @classmethod
    def setUpClass(cls):
        if PROGRAMS is None:
            raise AssertionError("this CI image has no Postgres; the cloud database is untested")
        cls.home = Path(tempfile.mkdtemp(prefix="hive-pg-"))
        cls.addClassCleanup(shutil.rmtree, cls.home, ignore_errors=True)
        cls.data = cls.home / "data"
        cls.tool("initdb", "-D", str(cls.data), "-U", "owner", "-A", "trust", "-E", "UTF8", "--no-sync")
        # Port 0 is not allowed, so a socket folder (POSIX) or a free port (Windows) is used.
        cls.port = "54329"
        listen = f"-k {cls.home} -c listen_addresses=''"
        cls.host = str(cls.home)
        if os.name == "nt":
            import socket
            with socket.socket() as probe:
                probe.bind(("127.0.0.1", 0))
                cls.port = str(probe.getsockname()[1])
            listen, cls.host = "-c listen_addresses=127.0.0.1", "127.0.0.1"
        cls.tool("pg_ctl", "-D", str(cls.data), "-l", str(cls.home / "log"), "-w", "-o",
                 f"-p {cls.port} {listen} -c fsync=off", "start")
        cls.addClassCleanup(cls.tool, "pg_ctl", "-D", str(cls.data), "-m", "immediate", "-w", "stop")

    @staticmethod
    def tool(name: str, *arguments: str) -> None:
        subprocess.run([str(PROGRAMS / f"{name}{SUFFIX}"), *arguments], check=True, timeout=120,
                       stdout=subprocess.DEVNULL, stdin=subprocess.DEVNULL)

    def setUp(self):
        self.database = self.new_database(self._testMethodName[-40:])
        self.install()

    def new_database(self, name: str) -> str:
        self.database = f"t_{name}"
        self.sql(f"create database {self.database}", database="postgres")
        if self.provider != "supabase":
            return self.database
        if self.sql("select 1 from pg_roles where rolname = 'anon'") == "":
            self.sql(SUPABASE_ROLES)
        else:
            self.sql(SUPABASE_ROLES.split("bypassrls;")[1])
        return self.database

    def run_sql(self, text: str, database: str | None = None) -> subprocess.CompletedProcess:
        # `-c` sends the whole text as one request, as the Supabase CLI does.
        return subprocess.run(
            [str(PROGRAMS / f"psql{SUFFIX}"), "-X", "-q", "-A", "-t", "-v", "ON_ERROR_STOP=1", "-h", self.host,
             "-p", self.port, "-U", "owner", "-d", database or self.database, "-c", text],
            capture_output=True, text=True, encoding="utf-8", timeout=120, stdin=subprocess.DEVNULL,
            env={**os.environ, "PGCLIENTENCODING": "UTF8"})

    def sql(self, text: str, database: str | None = None) -> str:
        done = self.run_sql(text, database)
        self.assertEqual(done.returncode, 0, done.stderr)
        return done.stdout.strip()

    def install_text(self) -> str:
        return "".join((CLOUD / name).read_text(encoding="utf-8") for name in ("schema.sql", f"{self.provider}.sql"))

    def install(self) -> None:
        self.sql(self.install_text())

    def push(self, *items: dict) -> list[dict]:
        return json.loads(self.sql(f"set role {self.caller}; select public.hive_push({quoted(list(items))}::jsonb)"))

    def pull(self, since: int = 0) -> list[dict]:
        return json.loads(self.sql(f"set role {self.caller}; select public.hive_pull({since})"))

    def seen(self, computer: str, system: str, day: str) -> list[dict]:
        return json.loads(self.sql(
            f"set role {self.caller}; select public.hive_seen('{computer}', '{system}', '{day}')"))

    def forget(self, computer: str) -> bool:
        # The Neon functions run for the owner here: a computer role may not call this one.
        role = "" if self.provider == "neon" else f"set role {self.caller}; "
        return json.loads(self.sql(f"{role}select public.hive_forget('{computer}')"))

    def probe(self) -> dict:
        return json.loads(self.sql(f"set role {self.caller}; select public.hive_probe()"))


class SharedChecks:
    """What must hold for every provider."""

    def test_changes_conflicts_and_deletions(self):
        self.assertEqual([row["version"] for row in self.push(change("a", content="한글\n'\"\\"), change("b"))], [1, 2])
        self.assertEqual(self.pull()[0]["content"], "한글\n'\"\\")
        answers = self.push(change("a", 0), change("b", 2, "new"), change("b", 2, "again"))
        self.assertEqual([row["status"] for row in answers], ["conflict", "stored", "conflict"])
        self.push(change("a", 1, "", deleted=True))
        self.assertEqual([(row["path"], row["version"], row["deleted"]) for row in self.pull(2)],
                         [("b", 3, False), ("a", 4, True)])
        self.assertNotIn("computer_id", self.pull()[0])
        probe = self.probe()
        self.assertEqual((probe["schema_version"], probe["min_client_schema"], probe["last_version"]), (1, 1, 4))
        self.assertGreater(probe["database_bytes"], 0)

    def test_the_list_of_computers_and_what_the_owner_sees_before_connecting(self):
        """SB-30: a person recognizes the right copy by its size and last use."""
        survey = lambda: json.loads(self.sql("select public.hive_survey()"))  # noqa: E731
        self.assertEqual(survey(), {"knowledge": 0, "last_sync_on": None})
        folder = ".hive/portable/collections/user-root"
        self.push(change(f"{folder}/Claims/a.md"), change(f"{folder}/Wiki/b.md"), change(f"{folder}/collection.json"),
                  change(f"{folder}/Claims/c.md"))
        self.push(change(f"{folder}/Claims/c.md", 4, "", deleted=True))
        self.seen("abcd1234", "windows", "2026-12-24")
        self.seen("efgh5678", "linux", "2026-12-25")
        self.assertEqual(survey(), {"knowledge": 2, "last_sync_on": "2026-12-25"})
        for computer, system, day in (("a'b", "linux", "2026-12-25"), ("abcd1234", "My-PC", "2026-12-25"),
                                      ("abcd1234", "linux", "today")):
            done = self.run_sql(f"set role {self.caller}; select public.hive_seen("
                                f"{quoted(computer)}, {quoted(system)}, {quoted(day)})")
            self.assertIn("violates check constraint", done.stderr)

    def test_tables_from_before_the_list_are_brought_up_to_date(self):
        self.push(change("a"))
        self.sql("drop function public.hive_survey(), public.hive_seen(text, text, text), public.hive_forget(text); "
                 "drop table public.hive_computers; alter table public.hive_state drop column computers")
        self.install()
        self.assertEqual(self.pull()[0]["path"], "a")
        self.assertEqual(self.seen("abcd1234", "windows", "2026-12-25")[0]["number"], 1)

    def test_a_missing_base_version_never_overwrites(self):
        self.push(change("a"))
        broken = change("a", content="lost")
        del broken["base_version"]
        self.assertEqual(self.push(broken)[0]["status"], "conflict")
        self.assertEqual(self.pull()[0]["content"], "x")

    def test_a_failed_batch_stores_nothing(self):
        broken = {**change("b"), "sha256": None}
        done = self.run_sql(f"set role {self.caller}; select public.hive_push({quoted([change('a'), broken])}::jsonb)")
        self.assertNotEqual(done.returncode, 0)
        self.assertEqual((self.pull(), self.probe()["last_version"]), ([], 0))

    def test_installing_again_keeps_the_data_and_a_newer_database_is_refused(self):
        self.push(change("a"))
        self.install()
        self.assertEqual(self.pull()[0]["path"], "a")
        self.sql("update public.hive_state set schema_version = 2")
        done = self.run_sql(self.install_text())
        self.assertNotEqual(done.returncode, 0)
        self.assertIn("needs a newer Hive", done.stderr)

    def test_pages_are_limited_by_count_and_size(self):
        too_many = [change(f"n{index}") for index in range(501)]
        done = self.run_sql(f"set role {self.caller}; select public.hive_push({quoted(too_many)}::jsonb)")
        self.assertIn("too many items", done.stderr)
        self.sql("insert into public.hive_items select 'n' || n, 'user-root', 'x', 's', n, false, 'd' "
                 "from generate_series(1, 501) n")
        self.assertEqual([len(self.pull()), len(self.pull(500))], [500, 1])
        self.sql("truncate public.hive_items; insert into public.hive_items select 'n' || n, 'user-root', "
                 "repeat('x', case n when 1 then 9000000 else 4000000 end), 's', n, false, 'd' "
                 "from generate_series(1, 4) n")
        for since, versions in ((0, [1]), (1, [2, 3]), (3, [4]), (4, [])):
            self.assertEqual([row["version"] for row in self.pull(since)], versions)

    def test_a_reader_misses_nothing_while_four_computers_write(self):
        failures: list[BaseException] = []

        def write(computer: int) -> None:
            try:
                for index in range(25):
                    self.push(change(f"{computer}/{index}/a"), change(f"{computer}/{index}/b"))
            except BaseException as error:  # noqa: BLE001 - reported on the main thread
                failures.append(error)

        writers = [threading.Thread(target=write, args=(computer,)) for computer in range(4)]
        for writer in writers:
            writer.start()
        seen, since = [], 0
        while True:
            finished = not any(writer.is_alive() for writer in writers)
            page = self.pull(since)
            seen += [row["path"] for row in page]
            since = page[-1]["version"] if page else since
            if finished and not page:
                break
        self.assertEqual(failures, [])
        self.assertEqual((len(seen), len(set(seen)), since), (200, 200, 200))

    def test_one_of_six_simultaneous_changes_to_a_path_wins(self):
        self.push(change("a"))
        results: list[str] = []
        writers = [threading.Thread(target=lambda text=str(number): results.append(
            self.push(change("a", 1, text))[0]["status"])) for number in range(6)]
        for writer in writers:
            writer.start()
        for writer in writers:
            writer.join()
        self.assertEqual(sorted(results), ["conflict"] * 5 + ["stored"])


@unittest.skipUnless(PROGRAMS or MUST_RUN, NO_SERVER)
class SupabaseDatabase(SharedChecks, DatabaseServer):
    def test_only_the_secret_key_role_reaches_tables_and_functions(self):
        self.push(change("a"))
        statements = ["select * from public.hive_items", "select * from public.hive_state",
                      "delete from public.hive_items", "select public.hive_probe()",
                      "select public.hive_pull(0)", "select public.hive_push('[]')",
                      "select * from public.hive_computers", "select public.hive_survey()",
                      "select public.hive_seen('abcd1234', 'windows', '2026-12-25')",
                      "select public.hive_forget('abcd1234')"]
        for role in ("anon", "authenticated"):
            for statement in statements:
                done = self.run_sql(f"set role {role}; {statement}")
                self.assertIn("permission denied", done.stderr, f"{role}: {statement}")
        # Rights granted later by mistake still show nothing, because no row policy exists.
        self.sql("grant select on public.hive_items to anon")
        self.assertEqual(self.sql("set role anon; select count(*) from public.hive_items"), "0")


@unittest.skipUnless(PROGRAMS or MUST_RUN, NO_SERVER)
class NeonDatabase(SharedChecks, DatabaseServer):
    provider = "neon"
    caller = "hive_sync_testcomputer"

    def install(self) -> None:
        super().install()
        if self.sql(f"select 1 from pg_roles where rolname = '{self.caller}'") == "":
            self.sql(f"create role {self.caller} login in role hive_sync")

    def test_a_computer_role_calls_the_functions_and_nothing_else(self):
        """SB-18: no direct way to the tables, for a computer or for anyone else."""
        self.push(change("a"))
        for statement in ("select * from public.hive_items", "delete from public.hive_items",
                          "select * from public.hive_state", "update public.hive_state set last_version = 0",
                          "select * from public.hive_computers", "select public.hive_forget('abcd1234')",
                          "truncate public.hive_items", "create table public.x (i int)", "create role evil"):
            done = self.run_sql(f"set role {self.caller}; {statement}")
            self.assertIn("permission denied", done.stderr, statement)
        # A role outside the group gets nothing, not even the functions.
        self.sql("create role outsider nologin")
        for statement in ("select public.hive_seen('abcd1234', 'windows', '2026-12-25')", "select public.hive_probe()", "select public.hive_pull(0)", "select public.hive_push('[]')"):
            done = self.run_sql(f"set role outsider; {statement}")
            self.assertIn("permission denied", done.stderr, statement)

    def test_temporary_objects_of_a_computer_never_replace_the_real_ones(self):
        self.push(change("a"))
        rows = self.sql(f"set role {self.caller}; create temp table hive_items (path text, version bigint); "
                        "create type pg_temp.jsonb as (x int); select public.hive_pull(0)")
        self.assertEqual(json.loads(rows)[0]["path"], "a")


@unittest.skipUnless(PROGRAMS or MUST_RUN, NO_SERVER)
class SameResults(DatabaseServer):
    def test_both_providers_answer_the_shared_cases_alike(self):
        """SB-20, SB-54."""
        steps = json.loads(CASES.read_text(encoding="utf-8"))["steps"]
        for kind in (SupabaseDatabase, NeonDatabase):
            store = kind("test_changes_conflicts_and_deletions")
            store.host, store.port = self.host, self.port
            store.new_database(f"same_{kind.provider}")
            store.install()
            for number, step in enumerate(steps):
                with self.subTest(provider=kind.provider, step=number):
                    if "push" in step:
                        answer = store.push(*step["push"])
                    elif "pull" in step:
                        answer = store.pull(step["pull"])
                    elif "seen" in step:
                        answer = store.seen(*step["seen"])
                    elif "forget" in step:
                        answer = store.forget(step["forget"])
                    else:
                        answer = store.probe()
                        self.assertGreater(answer.pop("database_bytes"), 0)
                    self.assertEqual(answer, step["answer"])


if __name__ == "__main__":
    unittest.main()
