"""Keep tests and qualification scripts away from the real user folder (OV170-323).

`enter` points every user-level folder that Hive, a host program, Git or npm looks up at a
disposable home and raises when one of them still leads elsewhere, so a test never continues
with a real path. `Watch` compares the real installation before and after a test run.
"""

from __future__ import annotations

import os
import shutil
import site
import sys
import tempfile
from collections.abc import Callable, Iterator, MutableMapping
from contextlib import contextmanager
from pathlib import Path

FENCE = "HIVE_USER_ROOT_FENCE"
# Folder variables and their place inside the disposable home.
FOLDERS = {
    "HOME": ".",
    "USERPROFILE": ".",
    "APPDATA": "AppData/Roaming",
    "LOCALAPPDATA": "AppData/Local",
    "XDG_CONFIG_HOME": ".config",
    "XDG_DATA_HOME": ".local/share",
    "XDG_STATE_HOME": ".local/state",
    "XDG_CACHE_HOME": ".cache",
    # Codex on Windows asks the system for the home folder and ignores USERPROFILE, so without
    # this variable it uses the real `~/.codex` (OV170-402).
    "CODEX_HOME": ".codex",
    "NPM_CONFIG_PREFIX": "npm-prefix",
    "NPM_CONFIG_CACHE": "npm-cache",
}
# Without these variables each host program uses its folder inside the disposable home.
REMOVED = ("CLAUDE_CONFIG_DIR", "GEMINI_CLI_HOME", "NPM_CONFIG_USERCONFIG",
           "NPM_CONFIG_GLOBALCONFIG")
# What an installation or an update writes and ordinary use of Hive and the hosts does not.
WATCHED = (
    ".hive/install", ".hive/migrations", ".hive/config/user-setup.yml",
    ".hive/config/user-active-skills.yml", ".hive/config/rag-trust.json",
    ".hive/runtime/usage-monitor/bin", ".hive/runtime/usage-monitor/config.json",
    ".hive/runtime/usage-monitor/disable.json", ".hive/runtime/usage-monitor/upgrade.json",
    ".claude/CLAUDE.md", ".claude/plugins/cache/aigent-hive",
    ".codex/AGENTS.md", ".codex/plugins/cache/aigent-hive",
    ".gemini/GEMINI.md", ".gemini/config/plugins/aigent-hive",
)
# The installed Hive renews its retry record on ordinary commands; Claude marks old plugin copies.
ORDINARY = ("pending-host-refresh", "pending-host-refresh.json", ".orphaned_at")
# Only the names directly inside: a new backup is the trace of an installation.
LISTED = ("hive-backups",)
# Only whether the folder exists: a test that creates one on a clean computer is caught.
ROOTS = (".hive", ".claude", ".codex", ".gemini", ".agents")


class IsolationError(RuntimeError):
    """A test or script would reach the real user folder."""


def account_home() -> Path:
    """The home folder in the operating system's account record, whatever the variables say."""
    if os.name == "nt":
        import ctypes
        from ctypes import wintypes

        advapi, kernel = ctypes.WinDLL("advapi32", use_last_error=True), ctypes.WinDLL("kernel32")
        userenv = ctypes.WinDLL("userenv", use_last_error=True)
        kernel.GetCurrentProcess.restype = wintypes.HANDLE
        advapi.OpenProcessToken.argtypes = [wintypes.HANDLE, wintypes.DWORD, ctypes.POINTER(wintypes.HANDLE)]
        userenv.GetUserProfileDirectoryW.argtypes = [wintypes.HANDLE, wintypes.LPWSTR,
                                                     ctypes.POINTER(wintypes.DWORD)]
        kernel.CloseHandle.argtypes = [wintypes.HANDLE]
        token, size = wintypes.HANDLE(), wintypes.DWORD(32768)
        buffer = ctypes.create_unicode_buffer(size.value)
        token_query = 0x0008
        if not advapi.OpenProcessToken(kernel.GetCurrentProcess(), token_query, ctypes.byref(token)):
            raise IsolationError("Windows did not open the account record")
        try:
            if not userenv.GetUserProfileDirectoryW(token, buffer, ctypes.byref(size)):
                raise IsolationError("Windows did not name the account's home folder")
        finally:
            kernel.CloseHandle(token)
        return Path(buffer.value)
    import pwd

    try:
        return Path(pwd.getpwuid(os.getuid()).pw_dir)
    except KeyError as error:
        raise IsolationError("the system has no account record for this user") from error


def disposable_runner() -> bool:
    """A GitHub-hosted runner, whose home folder is deleted after the job. No variable decides it."""
    home = account_home()
    return any(home == Path(account) and Path(tools).is_dir() for account, tools in (
        ("/home/runner", "/opt/hostedtoolcache"),
        ("/Users/runner", "/Users/runner/hostedtoolcache"),
        (r"C:\Users\runneradmin", r"C:\hostedtoolcache"),
    ))


def require_disposable_runner() -> int:
    """Prove in CI that this module and `real_home_guard.rs` still know GitHub's account names."""
    print(f"account home: {account_home()}; disposable runner: {disposable_runner()}")
    return 0 if disposable_runner() else 1


def is_real_home(path: Path) -> bool:
    return path.resolve() == account_home().resolve()


def refuse_real_home(path: Path, purpose: str) -> None:
    """Stop a script that was given the real user folder of a person's computer."""
    if is_real_home(path) and not disposable_runner():
        raise IsolationError(f"{purpose} refuses the real user folder; give it a temporary folder")


def environment(home: Path) -> dict[str, str]:
    """The variables that point at `home`; toolchains keep their real location."""
    real = account_home()
    values = {name: str(home if place == "." else home / place) for name, place in FOLDERS.items()}
    values.update({
        "CARGO_HOME": os.environ.get("CARGO_HOME") or str(real / ".cargo"),
        "RUSTUP_HOME": os.environ.get("RUSTUP_HOME") or str(real / ".rustup"),
        "PYTHONUSERBASE": os.environ.get("PYTHONUSERBASE") or site.getuserbase(),
        # `enter` writes a fixture identity there. A variable such as `GIT_AUTHOR_NAME` would
        # also win over the identity that a test sets in its own repository.
        "GIT_CONFIG_GLOBAL": str(home / ".gitconfig"),
        # The machine-wide Git settings (Git for Windows sets `core.autocrlf`) also stay out,
        # so line ends match the Linux CI runners.
        "GIT_CONFIG_NOSYSTEM": "1",
    })
    if os.name == "nt":
        drive, rest = os.path.splitdrive(str(home))
        values.update({"HOMEDRIVE": drive, "HOMEPATH": rest or "\\"})
    return values


def verify(home: Path, variables: MutableMapping[str, str] | None = None) -> None:
    """Raise unless every user-level folder in `variables` lies inside `home`."""
    variables = os.environ if variables is None else variables
    if is_real_home(home):
        raise IsolationError("the disposable home is the real user folder")
    resolved = home.resolve()
    if not resolved.is_dir():
        raise IsolationError(f"the disposable home does not exist: {home}")
    for name in FOLDERS:
        value = variables.get(name)
        if not value or not Path(value).resolve().is_relative_to(resolved):
            raise IsolationError(f"{name} does not lead into the disposable home")
    for name in REMOVED:
        value = variables.get(name)
        if value and not Path(value).resolve().is_relative_to(resolved):
            raise IsolationError(f"{name} still names a folder outside the disposable home")


def enter(home: Path, *, fence: Path | None = None,
          variables: MutableMapping[str, str] | None = None) -> Path:
    """Move `variables` (this process by default) into `home`, then prove it.

    `fence` also makes a published Hive refuse a user folder outside that folder.
    """
    variables = os.environ if variables is None else variables
    home = home.resolve()
    home.mkdir(parents=True, exist_ok=True)
    if is_real_home(home):
        raise IsolationError("the disposable home is the real user folder")
    values = environment(home)
    for name, place in FOLDERS.items():
        (home / place).mkdir(parents=True, exist_ok=True)
        assert name in values
    config = home / ".gitconfig"
    if not config.exists():
        config.write_text("[user]\n\tname = Hive Fixture\n\temail = fixture@example.invalid\n", encoding="utf-8")
    for name in list(variables):
        if name.upper() in REMOVED or (name.upper() in FOLDERS and name not in FOLDERS):
            del variables[name]
    variables.update(values)
    if fence is not None:
        variables[FENCE] = str(fence.resolve())
    verify(home, variables)
    return home


class Watch:
    """The state of the real installation when a test run starts."""

    def __init__(self, home: Path | None = None, program: str | None = None) -> None:
        self.home = home or account_home()
        # The installed program is looked up once, before a test changes PATH.
        found = program or shutil.which("hive")
        self.program = Path(found).resolve() if found else None
        self.before = self.state()

    def _entries(self) -> Iterator[Path]:
        for relative in WATCHED:
            path = self.home / relative
            yield path
            if path.is_dir() and not path.is_symlink():
                for folder, folders, files in os.walk(path):
                    folders[:] = [name for name in folders if name not in ORDINARY]
                    yield from (Path(folder) / name for name in files if name not in ORDINARY)
        for relative in LISTED:
            path = self.home / relative
            if path.is_dir():
                yield from path.iterdir()
        if self.program:
            yield self.program
            yield self.program.parent / "node_modules/aigent-hive/package.json"

    def state(self) -> dict[str, tuple[int, int] | bool]:
        state: dict[str, tuple[int, int] | bool] = {
            relative: (self.home / relative).exists() for relative in ROOTS}
        for path in self._entries():
            try:
                found = path.lstat()
            except OSError:
                continue
            name = path.relative_to(self.home).as_posix() if path.is_relative_to(self.home) else path.name
            # A folder counts by its files, so reading or locking inside it changes nothing.
            state[name] = True if path.is_dir() else (found.st_size, found.st_mtime_ns)
        return state

    def changes(self) -> list[str]:
        after = self.state()
        return sorted(name for name in self.before.keys() | after.keys()
                      if self.before.get(name) != after.get(name))

    def verify(self) -> None:
        changed = self.changes()
        if changed:
            shown = ", ".join(changed[:8]) + (f" and {len(changed) - 8} more" if len(changed) > 8 else "")
            raise IsolationError(
                f"the real Hive installation changed during the tests: {shown}. A test reached the real user "
                "folder, or someone installed Hive at the same time; find out which before running the tests again")


@contextmanager
def guarded() -> Iterator[Path]:
    """Run the body in a disposable home, then fail when the real installation changed."""
    watch = Watch()
    original = dict(os.environ)
    with tempfile.TemporaryDirectory(prefix="hive-test-home-", ignore_cleanup_errors=True) as folder:
        try:
            yield enter(Path(folder))
        finally:
            os.environ.clear()
            os.environ.update(original)
    watch.verify()


def run_script(main: Callable[[], int | None]) -> int | None:
    """Run a script that starts Hive: in a disposable home, and failed when the real one changed."""
    try:
        with guarded():
            return main()
    except IsolationError as error:
        print(f"isolated-home: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(require_disposable_runner())
