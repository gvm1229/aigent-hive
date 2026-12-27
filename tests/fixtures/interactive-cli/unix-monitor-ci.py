"""Qualify the background usage monitor on macOS and Linux (OV170-232).

`real`: a disposable GitHub-hosted macOS or Linux runner, with the real launchd or systemd
user session. It changes the runner user's own start-at-login entries, so it refuses a
personal computer.

`stand-in`: Linux only, anywhere. A stand-in `systemctl` on PATH keeps its state and the home
folder under `tests/work`; every other part (the `hive` program, the monitor process, the
entry files) is real. It proves no behaviour of systemd itself.

Both use a stand-in `codex` (version answer and a fixed `app-server` reply) as the sensor and a
stand-in session process named `codex`. No provider, login, model or real host is used.

CI runs `real` in the full run, and in the job `Usage monitor (Linux)` of a pull request that changes
the monitor or this file (OV170-430).
"""
import hashlib
import json
import os
from pathlib import Path
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import tomllib

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT))
from scripts import isolated_home
from scripts.test_artifacts import Run

assert sys.argv[1:] in (["real"], ["stand-in"]), "usage: unix-monitor-ci.py real|stand-in"
real = sys.argv[1] == "real"
mac = sys.platform == "darwin"
assert sys.platform in ("linux", "darwin"), "macOS and Linux only"
if real and not (os.environ.get("GITHUB_ACTIONS") == "true"
                 and os.environ.get("RUNNER_ENVIRONMENT") == "github-hosted"
                 and isolated_home.disposable_runner()):
    raise SystemExit("requires an isolated GitHub-hosted runner; personal installations excluded")
if not real and mac:
    raise SystemExit("the stand-in service manager exists for Linux only (launchctl has a fixed path)")

PRODUCT_VERSION = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))["workspace"]["package"]["version"]
candidate = Path(os.environ.get("HIVE_BIN", ROOT / "target/debug/hive")).resolve()
assert candidate.is_file(), "build the hive program first"

(ROOT / "tests/work").mkdir(parents=True, exist_ok=True)
work = Path(tempfile.mkdtemp(prefix="unix-monitor-ci-", dir=ROOT / "tests/work")).resolve()
user = work / "user"
fake_bin = work / "fake-bin"
session_bin = work / "session"
for folder in (user / ".hive/config", user / ".hive/install", fake_bin, session_bin):
    folder.mkdir(parents=True)
binary = work / "hive"
shutil.copyfile(candidate, binary)
binary.chmod(0o755)
# A Linux debug build carries its debug information (about 400 MB); the monitor refuses a
# staged copy over 128 MiB. Released programs are far smaller. Remove only that information.
if binary.stat().st_size > 100 * 1024 * 1024:
    subprocess.run(["strip", "-S", str(binary)], check=True, timeout=120)
    assert binary.stat().st_size < 128 * 1024 * 1024, "the program stays too large for a monitor copy"

# A token that stands only in a shell profile reaches the monitor (OV170-418): private homes only.
subprocess.run([sys.executable, str(Path(__file__).with_name("monitor-discord-token.py"))],
               env={**os.environ, "HIVE_BIN": str(binary)}, check=True, timeout=300)

home = Path(os.environ["HOME"]) if real else work / "home"
home.mkdir(exist_ok=True)
uid = os.getuid()
environment = {"HOME": str(home), "LANG": "C.UTF-8", "LC_ALL": "C.UTF-8",
               "PATH": os.pathsep.join([str(fake_bin), "/usr/local/bin", "/usr/bin", "/bin", "/usr/sbin", "/sbin"]),
               "CODEX_HOME": str(work / "codex-home"), "CLAUDE_CONFIG_DIR": str(work / "claude-home")}
if real and not mac and os.environ.get("XDG_CONFIG_HOME"):
    environment["XDG_CONFIG_HOME"] = os.environ["XDG_CONFIG_HOME"]

sha = lambda data: hashlib.sha256(data).hexdigest()
events = []
runtime = user / ".hive/runtime/usage-monitor"
monitor_path = runtime / "config.json"

# A shell program needs nothing but /bin/sh: launchd and systemd start the monitor without the
# environment of this job, where a Python from the runner's tool cache may not start.
SENSOR = r"""#!/bin/sh
# Stand-in Codex command: a version answer and one fixed app-server conversation.
if [ "$1" = "--version" ]; then
    echo "codex-cli 0.178.0"
    exit 0
fi
[ "$1" = "app-server" ] && [ "$2" = "--stdio" ] || exit 2
while IFS= read -r line; do
    id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
    [ -n "$id" ] || continue
    now=$(date +%s)
    limit='{"credits":{"balance":"0","hasCredits":false,"unlimited":false},"individualLimit":null,"limitId":"codex","limitName":null,"normalModelSlug":null,"planType":"plus","primary":{"resetsAt":'$((now + 3600))',"usedPercent":12,"windowDurationMins":300},"rateLimitReachedType":null,"secondary":{"resetsAt":'$((now + 259200))',"usedPercent":27,"windowDurationMins":10080},"spendControlReached":false}'
    case "$line" in
        *'"account/read"'*)
            result='{"account":{"type":"chatgpt","email":"stand-in@example.invalid","planType":"plus"},"requiresOpenaiAuth":true}' ;;
        *'"account/rateLimits/read"'*)
            result='{"ordinaryUsageAllowed":true,"rateLimits":'$limit',"rateLimitsByLimitId":{"codex":'$limit'}}' ;;
        *)
            result='{}' ;;
    esac
    printf '{"id":%s,"result":%s}\n' "$id" "$result"
done
"""

# A stand-in user systemd: `enable` links the unit, `start` runs its ExecStart with its
# Environment, `disable --now` ends that one process. It never restarts a failed process.
SYSTEMCTL = '''#!{python}
import json, os, shlex, signal, subprocess, sys, time
from pathlib import Path
state_path = Path({state!r})
folder = Path(os.environ["HOME"]) / ".config/systemd/user"
arguments = sys.argv[1:]
assert arguments[:1] == ["--user"], arguments
state = json.loads(state_path.read_text()) if state_path.exists() else {{}}
def alive(pid):
    try:
        os.kill(pid, 0)
    except (OSError, TypeError):
        return False
    try:
        return Path(f"/proc/{{pid}}/stat").read_text().rsplit(")", 1)[1].split()[0] != "Z"
    except OSError:
        return False
operation, *rest = arguments[1:]
if operation == "is-system-running":
    print("running"); raise SystemExit(0)
if operation in ("daemon-reload", "reset-failed"):
    raise SystemExit(0)
if rest[:1] == ["--now"]:
    now, rest = True, rest[1:]
else:
    now = False
unit = rest[0]
entry = state.setdefault(unit, {{"pid": None}})
link = folder / "default.target.wants" / unit
if operation == "is-enabled":
    text = "enabled" if link.is_symlink() else ("disabled" if (folder / unit).is_file() else "not-found")
    print(text); raise SystemExit(0 if text == "enabled" else 1)
if operation == "is-active":
    text = "active" if alive(entry["pid"]) else "inactive"
    print(text); raise SystemExit(0 if text == "active" else 3)
if operation == "enable":
    assert (folder / unit).is_file()
    link.parent.mkdir(parents=True, exist_ok=True)
    if not link.is_symlink():
        link.symlink_to(folder / unit)
elif operation == "start":
    if not alive(entry["pid"]):
        lines = (folder / unit).read_text().splitlines()
        command = shlex.split(next(l for l in lines if l.startswith("ExecStart=")).removeprefix("ExecStart=").replace("%%", "%").replace("$$", "$"))
        environment = {{"HOME": os.environ["HOME"]}}
        for line in lines:
            if line.startswith("Environment="):
                key, value = shlex.split(line.removeprefix("Environment=").replace("%%", "%"))[0].split("=", 1)
                environment[key] = value
        entry["pid"] = subprocess.Popen(command, env=environment, stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True).pid
elif operation == "disable":
    if link.is_symlink():
        link.unlink()
    if now and alive(entry["pid"]):
        os.killpg(entry["pid"], signal.SIGTERM)
        until = time.monotonic() + 10
        while alive(entry["pid"]) and time.monotonic() < until:
            try:
                os.waitpid(entry["pid"], os.WNOHANG)
            except OSError:
                pass
            time.sleep(.05)
        entry["pid"] = None
else:
    raise SystemExit("unsupported stand-in systemctl operation " + operation)
state_path.write_text(json.dumps(state))
'''


def executable(path, text):
    path.write_text(text, encoding="utf-8")
    path.chmod(0o755)


executable(fake_bin / "codex", SENSOR)
if not real:
    executable(fake_bin / "systemctl", SYSTEMCTL.format(python=sys.executable, state=str(work / "systemctl-state.json")))

run = Run(("격리 실행기의 실제 사용자 서비스로" if real else "대역 systemctl로") + " macOS·Linux 사용량 모니터 켜기·측정·끄기·다시 켜기",
          [sys.executable, str(Path(__file__).resolve()), *sys.argv[1:]],
          paths=[work.relative_to(ROOT).as_posix()], binary=candidate)
code = 1
session = None


def invoke(*args, expected=0):
    result = subprocess.run([str(binary), *args, "--output", "json"], env=environment, cwd=user,
                            stdin=subprocess.DEVNULL, capture_output=True, timeout=180)
    response = json.loads(result.stdout) if result.stdout.strip() else {}
    events.append({"arguments": list(args), "exit_code": result.returncode, "code": response.get("code"),
                   "message": response.get("message"), "stdout_sha256": sha(result.stdout)})
    assert result.returncode == expected, (args, result.returncode, response, result.stderr[-1000:])
    return response


def monitor(*args, expected=0):
    return invoke("usage", "monitor", *args, "--user-root", str(user), expected=expected)


def status():
    data = monitor("status")["data"]
    events.append({"monitor_status": {key: data.get(key) for key in (
        "controller_alive", "controller_heartbeat_fresh", "sensor_health", "monitoring_verified",
        "last_query_source", "last_query_error", "supported_on_this_os")},
        "observation_count": data["state"]["observation_count"], "controller_pid": data["state"]["controller_pid"]})
    return data


def wait_for(description, check, seconds):
    until = time.monotonic() + seconds
    last = None
    while time.monotonic() < until:
        last = check()
        if last:
            return last
        time.sleep(1)
    raise AssertionError(f"{description} did not happen within {seconds} s: {last!r}")


def manager(*args):
    """One read-only question to the real service manager."""
    result = subprocess.run(list(args), env=environment, stdin=subprocess.DEVNULL, capture_output=True, timeout=30)
    return result.returncode, result.stdout.decode(errors="replace").strip()


def entry_names():
    task = json.loads(monitor_path.read_text())["task_name"]
    assert task == "AigentHive-UsageMonitor-" + sha(str(user).lower().encode())[:16], task
    key = task.rsplit("-", 1)[1]
    if mac:
        label = "com.aigent-hive.usage-monitor." + key
        return label, [home / "Library/LaunchAgents" / (label + ".plist")]
    unit = "aigent-hive-usage-monitor-" + key + ".service"
    folder = Path(environment.get("XDG_CONFIG_HOME", home / ".config")) / "systemd/user"
    return unit, [folder / unit, folder / "default.target.wants" / unit]


def assert_registered():
    name, files = entry_names()
    for file in files:
        assert file.exists() or file.is_symlink(), f"missing autostart file {file}"
    text = files[0].read_text()
    staged = json.loads(monitor_path.read_text())["executable"]
    assert staged in text and str(user) in text and str(fake_bin) in text, text
    assert os.access(staged, os.X_OK), "the staged monitor copy is not runnable"
    if mac:
        assert "<key>RunAtLoad</key>\n\t<true/>" in text and "<key>SuccessfulExit</key>\n\t\t<false/>" in text
        if real:
            assert manager("/usr/bin/plutil", "-lint", str(files[0]))[0] == 0
            shown = manager("/bin/launchctl", "print", f"gui/{uid}/{name}")
            assert shown[0] == 0 and "state = running" in shown[1], shown
    else:
        assert "Restart=on-failure" in text and "WantedBy=default.target" in text
        assert manager("systemctl", "--user", "is-enabled", name) == (0, "enabled")
        assert manager("systemctl", "--user", "is-active", name) == (0, "active")
        if real:
            # systemd reports a fault in a unit as "<file>:<line>: <reason>".
            checked = subprocess.run(["systemd-analyze", "--user", "verify", str(files[0])], env=environment,
                                     stdin=subprocess.DEVNULL, capture_output=True, timeout=60)
            assert name.encode() not in checked.stdout + checked.stderr, checked.stderr.decode(errors="replace")[-1500:]
            events.append({"systemd_analyze_verify_exit": checked.returncode})
    events.append({"autostart_entry": name, "files": [str(file.relative_to(home)) for file in files],
                   "entry_sha256": sha(text.encode())})
    return name, files


def assert_unregistered(name, files):
    for file in files:
        assert not file.exists() and not file.is_symlink(), f"autostart file remains: {file}"
    leftovers = [path.name for folder in {file.parent for file in files} if folder.is_dir()
                 for path in folder.iterdir() if "aigent-hive" in path.name.lower()]
    assert leftovers == [], leftovers
    if mac:
        if real:
            assert manager("/bin/launchctl", "print", f"gui/{uid}/{name}")[0] != 0
    else:
        assert manager("systemctl", "--user", "is-active", name)[1] != "active"
        assert manager("systemctl", "--user", "is-enabled", name)[1] != "enabled"


def assert_removed(name, files):
    assert_unregistered(name, files)
    state = status()
    assert not state["controller_alive"] and state["verified_saved_selection"] is False, state
    assert json.loads((runtime / "disable.json").read_text())["phase"] == "complete"
    events.append({"autostart_removed": name})


def enable():
    preview = monitor("preview")["data"]
    assert preview["supports_current_os"] is True and preview["autostart"]["available"] is True, preview
    assert preview["autostart"]["kind"] == ("launchd-user-agent" if mac else "systemd-user-unit")
    assert preview["scheduled_task_operation"] == "register-current-user-login"
    result = monitor("enable", "--confirm", preview["preview_digest"])["data"]
    assert result["enabled"] is True and result["activation"] == "verified", result
    return preview["preview_digest"], result


def running(*words):
    """The processes whose command line holds every one of `words`, read from the process table."""
    listed = subprocess.run(["ps", "-axww", "-o", "pid=,command="], env=environment, stdin=subprocess.DEVNULL,
                            capture_output=True, check=True, timeout=30).stdout.decode(errors="replace")
    return [int(line.split(None, 1)[0]) for line in listed.splitlines() if all(str(word) in line for word in words)]


def uninstall_while_the_monitor_runs():
    """macOS checklist item 12: `hive uninstall` ends and unregisters a running monitor. The
    program is a direct installation, as in native-core-removal.py, so it removes itself too."""
    global binary
    installed = work / "prefix/bin/hive"
    receipt = work / "prefix/share/aigent-hive/install-receipt.json"
    installed.parent.mkdir(parents=True)
    receipt.parent.mkdir(parents=True)
    shutil.copyfile(binary, installed)
    installed.chmod(0o755)
    receipt.write_text(json.dumps({"schema_version": 1, "owner": "direct", "product": "aigent-hive",
        "version": PRODUCT_VERSION, "package_version": PRODUCT_VERSION,
        "artifact_sha256": "sha256:" + sha(installed.read_bytes())}), encoding="utf-8")
    binary = installed
    enable()
    name, files = assert_registered()
    # The stub record only answers the version question of `enable`; no host is installed here.
    (user / ".hive/install/claude.json").unlink()

    folder = files[0].parent
    foreign = folder / ("com.example.foreign.plist" if mac else "example-foreign.service")
    for path, data in {
        user / ".hive/history/fixture.md": b"Synthetic history of the user.\n",
        user / ".hive/knowledge/note.md": b"Synthetic canonical knowledge.\n",
        user / ".hive/config/projects.yml": b"projects: []\n",
        user / "project/README.md": b"Synthetic project source.\r\n",
        work / "prefix/unrelated.txt": b"Not owned by Hive.\n",
        foreign: b"# another program's entry\n",
    }.items():
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
    try:
        kept = {path: path.read_bytes() for path in [
            user / ".hive/config/user-setup.yml", user / ".hive/history/fixture.md",
            user / ".hive/knowledge/note.md", user / ".hive/config/projects.yml",
            user / "project/README.md", work / "prefix/unrelated.txt",
            *(path for path in folder.iterdir() if path.is_file() and path not in files)]}
        assert foreign in kept
        unchanged = lambda: all(path.is_file() and path.read_bytes() == data for path, data in kept.items())

        def still_running():
            entries = [path for path in folder.iterdir() if "aigent-hive" in path.name and path.is_file()]
            assert entries == [files[0]], entries
            state = status()
            controller = state["state"]["controller_pid"]
            # The controller's helper process that asks Codex runs from the same staged copy.
            controllers = running(runtime, "usage monitor run")
            assert state["controller_alive"] and controllers == [controller], (controllers, state)
            return controller

        controller = still_running()
        arguments = ("uninstall", "--user-root", str(user))
        plan = invoke(*arguments, "--dry-run")["data"]["preview"]
        assert plan["core"]["owner"] == "direct" and plan["monitor"]["configured"] and not plan["hosts"], plan
        assert invoke(*arguments, expected=2)["code"] == "hive.uninstall-needs-input"
        assert still_running() == controller and unchanged(), "an unconfirmed removal changed something"

        processes = running(runtime)
        removed = invoke(*arguments, "--confirm")
        finished = time.monotonic()
        left = running(runtime, "usage monitor run")
        assert removed["code"] == "hive.user-uninstall-complete", removed
        assert removed["data"]["steps"]["monitor"] == "stopped" and removed["data"]["completion_verified"], removed
        assert_unregistered(name, files)
        assert left == [], f"a monitor controller outlived the removal: {left}"
        # The helper and its Codex process end by themselves when the controller's pipe closes.
        wait_for("the end of the monitor's helper processes",
                 lambda: not running(runtime) and not running(fake_bin / "codex"), 15)
        helpers = round(time.monotonic() - finished, 1)
        assert not installed.exists() and not receipt.exists() and not any((runtime / "bin").glob("*"))
        assert json.loads(monitor_path.read_text())["enabled"] is False
        assert unchanged(), [str(path) for path, data in kept.items()
                             if not path.is_file() or path.read_bytes() != data]
        events.append({"uninstalled_while_running": {"entry": name, "controller_before": controller,
            "exit_code": 0, "code": removed["code"], "steps": removed["data"]["steps"], "autostart_files_left": 0,
            "service_manager_knows_entry": False, "processes_before": len(processes),
            "controllers_left": left, "helpers_gone_within_seconds": helpers,
            "kept_unchanged": [path.name for path in kept]}})
    finally:
        foreign.unlink(missing_ok=True)


def refusals_speak_the_stored_language(defaults):
    """OV170-359: without a known home folder no service manager can be used, on macOS and Linux
    alike. The preview, the refused apply and `enable` name one reason in Korean."""
    reason = "이 세션의 홈 폴더 또는 사용자 확인 불가"
    refused_root = work / "refused"
    (refused_root / ".hive/config").mkdir(parents=True)
    (refused_root / ".hive/install").mkdir(parents=True)
    answers = json.loads(json.dumps(defaults))
    answers["interface_language"] = "ko"
    document = work / "refused-answers.json"
    document.write_text(json.dumps(answers), encoding="utf-8")
    setup = ("setup", "--scope", "user", "--answers", str(document), "--user-root", str(refused_root))
    # Setup asks the selected host for its state first; the runner has no Claude Code. Only this
    # check sees the stand-in: an installed app without any plugin.
    host_bin = work / "refused-bin"
    host_bin.mkdir()
    executable(host_bin / "claude", """#!/bin/sh
case "$*" in
    --version) echo "2.1.0 (Claude Code)" ;;
    *" list --json") echo "[]" ;;
    *) exit 2 ;;
esac
""")
    kept = dict(environment)
    del environment["HOME"]
    environment["PATH"] = os.pathsep.join([str(host_bin), environment["PATH"]])
    try:
        previewed = invoke(*setup, "--dry-run")["data"]["monitor_activation"]
        assert previewed["platform_eligible"] is False and previewed["refusal"]["apply"] == "refused", previewed
        assert reason in previewed["refusal"]["ko"], previewed
        text = subprocess.run([str(binary), *setup, "--dry-run"], env=environment, cwd=user,
                              stdin=subprocess.DEVNULL, capture_output=True, timeout=180)
        assert text.returncode == 0 and previewed["refusal"]["ko"] in text.stdout.decode(), text
        applied = invoke(*setup, "--apply", expected=2)
        assert applied["message"] == previewed["refusal"]["ko"], applied
        assert applied["data"]["diagnostic"]["original_message"] == applied["message"], applied
        saved = refused_root / ".hive/config/user-setup.yml"
        assert not saved.exists(), "a refused setup wrote its settings"
        saved.write_text(json.dumps(answers), encoding="utf-8")
        blocked = invoke("usage", "monitor", "enable", "--confirm", "sha256:" + "0" * 64,
                         "--user-root", str(refused_root), expected=4)
        assert reason in blocked["message"], blocked
        assert "monitor autostart unavailable" in blocked["data"]["diagnostic"]["message_en"], blocked
    finally:
        environment.update(kept)
    events.append({"refused_in_korean": blocked["message"]})


def prepare_linux_user_session():
    """A hosted runner's steps run outside a login session: without lingering the runner user
    has no systemd user session. First prove the refusal, then start that session."""
    runtime_dir = f"/run/user/{uid}"
    blocked = monitor("preview")["data"]
    if not blocked["supports_current_os"]:
        assert blocked["autostart"] == {"kind": "systemd-user-unit", "available": False,
            "reason": blocked["autostart"]["reason"], "reason_ko": blocked["autostart"]["reason_ko"]}
        assert "systemd" in blocked["autostart"]["reason"], blocked
        assert blocked["scheduled_task_operation"] == "none-autostart-unavailable"
        # What `enable` would refuse shows its reason instead of a fingerprint (OV170-397).
        assert "preview_digest" not in blocked, blocked
        assert "monitor autostart unavailable" in blocked["enable_refusal"], blocked
        refused = monitor("enable", "--confirm", "sha256:" + "0" * 64, expected=4)
        assert "monitor autostart unavailable" in refused["message"], refused
        assert not monitor_path.exists(), "a refused activation wrote a configuration"
        events.append({"refused_without_user_session": blocked["autostart"]["reason"]})
    else:
        events.append({"refused_without_user_session": "not exercised: a user session already exists"})
    subprocess.run(["sudo", "loginctl", "enable-linger", str(uid)], check=True, timeout=60)
    environment["XDG_RUNTIME_DIR"] = runtime_dir
    environment["DBUS_SESSION_BUS_ADDRESS"] = f"unix:path={runtime_dir}/bus"
    wait_for("the systemd user session", lambda: manager("systemctl", "--user", "is-system-running")[1]
             in ("running", "degraded"), 60)


try:
    defaults = invoke("setup", "--scope", "user", "--describe")["data"]["expedited_defaults"]
    # Claude Code only: Codex is not a selected or installed Hive host in this fixture.
    defaults.update(interface_language="en", selected_hosts=["claude"])
    defaults["wiki"]["enabled"] = False
    defaults["usage_monitor"]["monitor_enabled"] = True
    defaults["usage_monitor"]["midway"]["enabled"] = True
    (user / ".hive/config/user-setup.yml").write_text(json.dumps(defaults), encoding="utf-8")
    (user / ".hive/install/claude.json").write_text(json.dumps({"product_version": PRODUCT_VERSION}), encoding="utf-8")
    assert not (user / ".hive/install/codex.json").exists()
    refusals_speak_the_stored_language(defaults)
    if real and not mac:
        prepare_linux_user_session()

    # 1. Enable while no Codex runs: registered, started, waiting.
    first_digest, first = enable()
    assert first["health"]["state"] == "idle-awaiting-Codex", first
    name, files = assert_registered()
    idle = status()
    assert idle["controller_alive"] and idle["controller_heartbeat_fresh"], idle
    assert idle["sensor_health"] == "idle" and idle["state"]["observation_count"] == 0, idle
    assert idle["supported_on_this_os"] is True
    # The same consent again only verifies the finished activation; nothing is registered twice.
    assert monitor("enable", "--confirm", first_digest)["data"]["operation_id"] == first["operation_id"]
    assert_registered()

    # 2. A short run: a session process named `codex` appears; the stand-in sensor is read.
    shutil.copyfile(shutil.which("sleep", path=environment["PATH"]), session_bin / "codex")
    (session_bin / "codex").chmod(0o755)
    session = subprocess.Popen([str(session_bin / "codex"), "900"], env=environment,
                               stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    measured = wait_for("a Codex measurement", lambda: (lambda state: state if state["state"]["observation_count"] >= 2
                        and state["sensor_health"] == "healthy" else None)(status()), 90)
    assert measured["monitoring_verified"] is True and measured["last_query_error"] is None, measured
    assert measured["state"]["last_success"] and measured["state"]["baseline"], measured["state"]
    assert measured["last_query_source"] in ("persistent", "fresh-process"), measured
    events.append({"stand_in_measurement": {"source": measured["last_query_source"],
                                            "windows": len(measured["state"]["baseline"])}})
    providers = {entry["tool"]: entry for entry in measured["providers"]}
    assert providers["codex"]["measured_while"]["code"] == "codex-process-running", providers["codex"]
    assert providers["claude"]["limitation"]["code"] == "claude-login-not-used", providers["claude"]
    # Codex is not a selected Hive host here, so its value is measured but not kept or announced.
    assert providers["codex"]["state"] == "not-selected", providers["codex"]

    # 3. Restart after failure: only the real service managers do this.
    if real:
        before = measured["state"]["controller_pid"]
        killed = time.monotonic()
        os.kill(before, signal.SIGKILL)
        restarted = wait_for("a restart after the monitor was killed", lambda: (lambda state: state
            if state["controller_alive"] and state["state"]["controller_pid"] != before else None)(status()), 90 if mac else 150)
        events.append({"restarted_after_kill": {"before": before, "after": restarted["state"]["controller_pid"],
                                                "seconds": round(time.monotonic() - killed, 1)}})
        assert_registered()

    # 4. Disable: the entry and its files are gone, the history stays.
    history = runtime / "retained-history.txt"
    history.write_bytes(b"Owned synthetic history; preserve across disable and activation.\n")
    stopped = monitor("disable")["data"]
    assert stopped["enabled"] is False and stopped["controller_stopped"] is True, stopped
    assert_removed(name, files)
    assert history.is_file()

    # 5. Enable again needs a new preview; the old consent is refused. Codex is in use now.
    assert "cancelled this activation" in monitor("enable", "--confirm", first_digest, expected=3)["message"]
    assert not json.loads(monitor_path.read_text())["enabled"]
    second_digest, second = enable()
    assert second_digest != first_digest and second["health"]["state"] == "healthy", second
    assert second["health"]["fresh_observations"] >= 4, second
    assert_registered()
    assert history.is_file()
    monitor("disable")
    assert_removed(name, files)

    # 6. An entry that Hive did not write is kept, and the activation is refused.
    files[0].parent.mkdir(parents=True, exist_ok=True)
    foreign = "# another program's entry\n"
    files[0].write_text(foreign)
    try:
        preview = monitor("preview")["data"]
        refused = monitor("enable", "--confirm", preview["preview_digest"], expected=3)
        assert "differs or was disabled; preserved" in refused["message"], refused
        assert files[0].read_text() == foreign, "a foreign entry was changed"
        events.append({"foreign_entry_preserved": True})
    finally:
        files[0].unlink()
    # The same consent finishes once the foreign entry is gone.
    resumed = monitor("enable", "--confirm", preview["preview_digest"])["data"]
    assert resumed["activation"] == "verified", resumed
    assert_registered()
    monitor("disable")
    assert_removed(name, files)

    # 7. Remove Hive while the monitor runs.
    uninstall_while_the_monitor_runs()
    code = 0
except BaseException as failure:
    events.append({"failure": str(failure)[:2500]})
    raise
finally:
    if session is not None:
        session.kill()
        session.wait()
    # Product ownership checks govern cleanup; no name pattern and no process-name kill.
    if monitor_path.exists() and json.loads(monitor_path.read_text()).get("enabled"):
        try:
            monitor("disable")
        except Exception as failure:
            events.append({"cleanup_error": str(failure)[:1500]})
            code = 1
    diagnostics = {}
    for name in ["config.json", "disable.json", "startup.json", "state.json"]:
        path = runtime / name
        if path.is_file():
            diagnostics[name] = json.loads(path.read_text())
    run.finish(code, details={"events": events, "diagnostics": diagnostics,
        "candidate_sha256": sha(candidate.read_bytes()), "mode": sys.argv[1], "platform": sys.platform,
        "scope": ("GitHub-hosted runner; the real launchd or systemd user session keeps the candidate monitor. "
                  if real else "Stand-in systemctl with a private home; no systemd behaviour is proved. ")
                 + "Stand-in Codex sensor and session process; Claude Code is the only installed Hive host. "
                   "No provider, login, model, real host, new login or reboot."})
# The job log is the evidence a reader of the run sees first.
print(json.dumps({"unix_monitor_ci": "PASS" if code == 0 else "FAIL", "mode": sys.argv[1], "platform": sys.platform,
                  "steps": [event for event in events if "arguments" not in event and "monitor_status" not in event]},
                 ensure_ascii=False, indent=1))
raise SystemExit(code)
