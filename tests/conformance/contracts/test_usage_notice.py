"""Usage-guard notices never open a window on any OS (OV170-053).

Hive 0.17.0 removed the Windows PowerShell notice window. Usage-guard alerts go to Discord
only. This static check covers Windows, macOS and Linux sources of the usage guard, the
Discord path and the session hooks. No monitor, app interruption, or installation runs.
"""
from __future__ import annotations

from pathlib import Path
import re
import unittest

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "crates/hive-cli/src"

# Every usage-guard path: monitor, halt control, sensors, Discord delivery, session hooks.
USAGE_GUARD_SOURCES = (
    [SRC / "usage_monitor.rs", SRC / "usage_control.rs", SRC / "usage.rs", SRC / "discord.rs",
     SRC / "workspace/hooks.rs", SRC / "project_upgrade/sync.rs"]
    + sorted((SRC / "usage_monitor").rglob("*"))
    + sorted((SRC / "usage_control").rglob("*"))
    + sorted((SRC / "usage").rglob("*"))
)

# UI entry points per OS. Windows: WinForms, WPF, message boxes, toasts, a visible console.
# macOS: AppleScript dialogs and notifications, terminal-notifier, a Terminal window.
# Linux: desktop notification and dialog tools.
UI_PATTERNS = {
    "windows": [r"System\.Windows\.Forms", r"PresentationFramework", r"MessageBox",
                r"ShowDialog", r"ToastNotification", r"BurntToast", r"notice\.ps1",
                r"-WindowStyle\s+(Normal|Maximized|Minimized)"],
    "macos": [r"display\s+(dialog|notification|alert)", r"terminal-notifier",
              r"NSUserNotification", r"UNUserNotification", r"Terminal\.app",
              r"open\s+-a\s+Terminal"],
    "linux": [r"notify-send", r"zenity", r"kdialog", r"xmessage", r"gdbus\s+call.*Notifications"],
}


class UsageGuardHasNoWindow(unittest.TestCase):
    def test_notice_window_assets_and_preview_tools_are_gone(self):
        for relative in ["crates/hive-cli/src/usage_monitor/notice.ps1",
                         "scripts/preview-usage-notice.ps1",
                         "scripts/qualify-usage-notice.py"]:
            self.assertFalse((ROOT / relative).exists(), relative)

    def test_no_usage_guard_source_spawns_a_ui_on_any_os(self):
        files = [path for path in USAGE_GUARD_SOURCES if path.is_file()]
        self.assertGreater(len(files), 20)
        for system, patterns in UI_PATTERNS.items():
            for path in files:
                text = path.read_text(encoding="utf-8", errors="replace")
                for pattern in patterns:
                    self.assertIsNone(re.search(pattern, text),
                                      f"{system}: {pattern} in {path.relative_to(ROOT)}")

    def test_osascript_use_is_limited_to_the_hidden_update_identity_check(self):
        users = sorted(path.relative_to(ROOT).as_posix() for path in SRC.rglob("*.rs")
                       if "osascript" in path.read_text(encoding="utf-8", errors="replace"))
        self.assertEqual(users, ["crates/hive-cli/src/update_bridge/macos.rs"])
        script = (SRC / "update_bridge/macos-kernel-identity.js").read_text(encoding="utf-8")
        self.assertNotRegex(script, r"display|Application\(['\"]System Events|doShellScript")

    def test_scheduled_task_action_is_windowless_and_not_powershell(self):
        source = (SRC / "usage_monitor.rs").read_text(encoding="utf-8")
        start = source.index("fn task_launcher(")
        body = source[start:source.index("\n}\n", start)]
        self.assertIn('"conhost.exe"', body)
        self.assertIn("--headless", body)
        self.assertNotIn("powershell", body.lower())
        self.assertNotIn("WindowStyle", body)

    def test_monitor_notices_use_the_discord_path(self):
        alert = (SRC / "usage_monitor/alert.rs").read_text(encoding="utf-8")
        self.assertIn("crate::discord::notify_content_with", alert)
        self.assertIn("thread::spawn", alert)
        monitor = (SRC / "usage_monitor.rs").read_text(encoding="utf-8")
        self.assertNotIn("platform::notify", monitor)
        self.assertGreaterEqual(monitor.count("alert::send("), 2)


if __name__ == "__main__":
    unittest.main()
