"""Does the background usage monitor find the Discord bot token? (OV170-418)

Runs the real `hive usage monitor run` with the short environment that launchd or systemd gives
a background program, a private home folder and a FAKE token. Every network request goes to a
stand-in proxy of this script, which notes the requested host and refuses it, so nothing reaches
Discord. No service manager, login, provider or real setting is used.

    python tests/fixtures/interactive-cli/monitor-discord-token.py
"""
import hashlib
import json
import os
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time
import tomllib

ROOT = Path(__file__).resolve().parents[3]
NAME = "HIVE_DISCORD_BOT_TOKEN"
# The shape of a token, made of fixed parts; it opens nothing.
TOKEN = ".".join(["FAKE" * 7, "FAKE00", "fake-token-for-tests-" * 2])
CHANNEL = "123456789012345678"
NOISE = 'echo "welcome back"; printf "no line end "\n'

assert sys.platform in ("linux", "darwin"), "macOS and Linux only"
candidate = Path(os.environ.get("HIVE_BIN", ROOT / "target/debug/hive")).resolve()
assert candidate.is_file(), "build the hive program first"
version = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))["workspace"]["package"]["version"]


class RefusingProxy:
    """Accepts a connection, keeps the first line of the request and closes."""

    def __init__(self):
        self.asked = []
        self.server = socket.create_server(("127.0.0.1", 0))
        threading.Thread(target=self.serve, daemon=True).start()

    def serve(self):
        while True:
            try:
                connection, _ = self.server.accept()
            except OSError:
                return
            with connection:
                connection.settimeout(5)
                try:
                    # The program sends the request in small pieces; one read may hold only "CONNECT ".
                    request = b""
                    while b"\r\n\r\n" not in request and (piece := connection.recv(4096)):
                        request += piece
                    self.asked.append(request.split(b"\r\n")[0].decode(errors="replace"))
                    connection.sendall(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                except OSError:
                    pass

    @property
    def url(self):
        return f"http://127.0.0.1:{self.server.getsockname()[1]}"


def shells():
    """The shells of this computer with the file each one reads and how it exports a value."""
    export = f'export {NAME}="{TOKEN}"\n'
    rows = [("zsh", ".zshenv", export), ("zsh", ".zprofile", export), ("zsh", ".zshrc", export),
            ("bash", ".bash_profile", export), ("bash", ".profile", export),
            ("fish", ".config/fish/config.fish", f'set -gx {NAME} "{TOKEN}"\n')]
    for shell, file, line in rows:
        path = shutil.which(shell, path="/bin:/usr/bin:/usr/local/bin:/opt/homebrew/bin")
        yield shell, path, file, line


def process_list():
    """Every visible command line, or `None` where this computer does not let us look."""
    try:
        listed = subprocess.run(["ps", "-axww", "-o", "command="], capture_output=True, timeout=30)
    except OSError:
        return None
    return listed.stdout if listed.returncode == 0 else None


def run_case(work, name, shell, profile, extra=None, seconds=45):
    """Start one monitor and return its notice outcome, its state and every byte it left."""
    folder = work / name
    home, user = folder / "home", folder / "user"
    for path in (home, folder / "tmp", user / ".hive/config", user / ".hive/install",
                 user / ".hive/runtime/usage-monitor/bin", user / ".hive/runtime/usage-readings/tools"):
        path.mkdir(parents=True)
    if profile:
        target = home / profile[0]
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(profile[1], encoding="utf-8")
    proxy = RefusingProxy()
    environment = {"HOME": str(home), "PATH": "/usr/bin:/bin:/usr/sbin:/sbin", "SHELL": shell,
                   "USER": "stand-in", "LOGNAME": "stand-in", "TMPDIR": str(folder / "tmp"),
                   "HTTPS_PROXY": proxy.url, "HTTP_PROXY": proxy.url, "ALL_PROXY": proxy.url,
                   "CLAUDE_CONFIG_DIR": str(folder / "claude"), "CODEX_HOME": str(folder / "codex"), **(extra or {})}
    binary = user / ".hive/runtime/usage-monitor/bin/hive"
    # Not copied by this process: a program that another thread starts meanwhile would hold the new
    # file open for writing for a moment, and Linux then refuses to run it ("Text file busy").
    subprocess.run(["cp", str(candidate), str(binary)], check=True, timeout=60)
    binary.chmod(0o755)
    describe = subprocess.run([str(binary), "setup", "--scope", "user", "--describe", "--output", "json"],
                              env=environment, cwd=user, stdin=subprocess.DEVNULL, capture_output=True, timeout=60)
    settings = json.loads(describe.stdout)["data"]["expedited_defaults"]
    settings.update(interface_language="en", selected_hosts=["claude"])
    settings["wiki"]["enabled"] = False
    settings["usage_monitor"]["monitor_enabled"] = True
    settings["usage_monitor"]["midway"]["enabled"] = True
    settings["usage_monitor"]["discord"].update(enabled=True, default_channel_id=CHANNEL)
    (user / ".hive/config/user-setup.yml").write_text(json.dumps(settings), encoding="utf-8")
    (user / ".hive/install/claude.json").write_text(json.dumps({"product_version": version}), encoding="utf-8")
    now = int(time.time())
    # One percent is left: the monitor announces the reached floor as soon as it starts.
    (user / ".hive/runtime/usage-readings/tools/claude.json").write_text(json.dumps({
        "schema_version": 1, "tool": "claude", "source": "claude-statusline", "observed_at_unix_seconds": now,
        "limits": {"five-hour": {"remaining_percent": 1.0, "resets_at_unix_seconds": now + 7200}}}), encoding="utf-8")
    runtime = user / ".hive/runtime/usage-monitor"
    (runtime / "config.json").write_text(json.dumps({
        "schema_version": 1, "enabled": True, "version": version, "executable": str(binary),
        "executable_digest": "sha256:" + hashlib.sha256(binary.read_bytes()).hexdigest(),
        "task_name": "AigentHive-UsageMonitor-" + hashlib.sha256(str(user).lower().encode()).hexdigest()[:16],
        "arguments": f'usage monitor run --user-root "{user}" --output json'}), encoding="utf-8")
    log = folder / "monitor.log"
    with log.open("wb") as output:
        monitor = subprocess.Popen([str(binary), "usage", "monitor", "run", "--user-root", str(user), "--output", "json"],
                                   env=environment, cwd="/", stdin=subprocess.DEVNULL, stdout=output, stderr=output)
        arguments = b""
        try:
            until = time.monotonic() + seconds
            outcome = None
            begun = time.monotonic()
            while time.monotonic() < until and monitor.poll() is None and outcome is None:
                time.sleep(.25)
                arguments += process_list() or b""
                notices = user / ".hive/runtime/usage-readings/tools/notices.json"
                try:
                    outcome = json.loads(notices.read_text())["tools"]["claude"].get("outcome")
                except (OSError, ValueError, KeyError):
                    pass
            took = round(time.monotonic() - begun, 1)
            time.sleep(1.5)  # The monitor writes its state once a second.
            shown = subprocess.run([str(binary), "usage", "monitor", "status", "--user-root", str(user)],
                                   env=environment, cwd=user, stdin=subprocess.DEVNULL, capture_output=True, timeout=60)
            try:
                state = json.loads((runtime / "state.json").read_text())
            except (OSError, ValueError):
                state = {}
        finally:
            monitor.terminate()
            monitor.wait(10)
            proxy.server.close()
    log_text = log.read_bytes()
    if outcome is None:
        raise AssertionError(f"{name}: no notice was tried within {seconds} s: {log_text[-600:]!r}")
    # The token may stand only in the profile this script wrote.
    secret = TOKEN.encode()
    written = home / profile[0] if profile else None
    leaks = [str(path.relative_to(folder)) for path in folder.rglob("*")
             if path.is_file() and path not in (written, binary) and secret in path.read_bytes()]
    leaks += [place for place, data in (("status output", shown.stdout + shown.stderr), ("process list", arguments))
              if secret in data]
    return {"outcome": outcome, "discord_token": (state.get("discord_token") or {}).get("result"),
            "asked": proxy.asked, "leaks": leaks, "seconds": took, "status": shown.stdout.decode(errors="replace")}


def main():
    (ROOT / "tests/work").mkdir(parents=True, exist_ok=True)
    work = Path(tempfile.mkdtemp(prefix="monitor-token-", dir=ROOT / "tests/work")).resolve()
    first = next(path for _, path, _, _ in shells() if path)
    slow = work / "slow-shell"
    slow.write_text("#!/bin/sh\nexec sleep 60\n")
    broken = work / "broken-shell"
    broken.write_text("#!/bin/sh\nexit 7\n")
    for path in (slow, broken):
        path.chmod(0o755)
    # A debug build can pass the 128 MiB that the monitor accepts for its program; a released one is
    # far smaller. Remove only the debug information, as unix-monitor-ci.py does.
    global candidate
    if candidate.stat().st_size > 100 * 1024 * 1024:
        smaller = work / "hive"
        shutil.copyfile(candidate, smaller)
        smaller.chmod(0o755)
        subprocess.run(["strip", "-S", str(smaller)], check=True, timeout=120)
        assert smaller.stat().st_size < 128 * 1024 * 1024, "the program stays too large for a monitor copy"
        candidate = smaller
    # macOS checks a new script at its first start, behind the new programs below, for seconds.
    # A real shell is long known; only this stand-in must not lose its time there.
    assert subprocess.run([str(broken)], timeout=60).returncode == 7
    # name, shell, profile, extra environment, expected outcome, expected token state
    cases, skipped = [], []
    for shell, path, file, line in shells():
        label = f"{shell} {file}"
        if path:
            cases.append((label, path, (file, NOISE + line + NOISE), None, "delivery-failed", "login-shell"))
        else:
            skipped.append(f"{label}: {shell} is not installed")
    if process_list() is None:
        skipped.append("token in the process list: this computer does not let us read it")
    cases += [("already in the environment", str(broken), None, {NAME: TOKEN}, "delivery-failed", "environment"),
              ("no token anywhere", first, None, None, "missing-bot-token", "not-set"),
              ("the shell is too slow", str(slow), None, None, "missing-bot-token", "shell-timed-out"),
              ("the shell fails", str(broken), None, None, "missing-bot-token", "shell-failed")]
    failures = []
    results = [None] * len(cases)

    def work_on(index):
        name, shell, profile, extra, *_ = cases[index]
        try:
            results[index] = run_case(work, f"case-{index}", shell, profile, extra)
        except Exception as failure:
            results[index] = failure

    threads = [threading.Thread(target=work_on, args=(index,)) for index in range(len(cases))]
    for thread in threads:
        thread.start()
    for thread in threads:
        thread.join()
    for (name, _, _, _, outcome, token), result in zip(cases, results):
        if isinstance(result, Exception):
            problems = [str(result)]
        else:
            problems = [f"{what}: expected {wanted!r}, found {found!r}" for what, wanted, found in (
                ("outcome", outcome, result["outcome"]), ("token state", token, result["discord_token"]),
                ("token found in", [], result["leaks"]),
                ("asked for discord.com", outcome == "delivery-failed",
                 any("discord.com" in line for line in result["asked"])),
                ("status names the token", True, "Discord bot token" in result["status"])) if wanted != found]
        if problems and isinstance(result, dict):
            problems.append(f"after {result['seconds']} s the status said: " + result["status"][-700:].replace("\n", " | "))
        seconds = f" ({result['seconds']} s)" if isinstance(result, dict) else ""
        print(("FAIL " if problems else "PASS ") + name + seconds + "".join("\n     " + problem for problem in problems))
        failures += problems
    for reason in skipped:
        print("SKIP " + reason)
    shutil.rmtree(work)
    print(f"{'FAIL' if failures else 'PASS'} background monitor and the Discord bot token on {sys.platform}: "
          f"{len(cases)} cases, {len(skipped)} checks skipped")
    return 1 if failures else 0


raise SystemExit(main())
