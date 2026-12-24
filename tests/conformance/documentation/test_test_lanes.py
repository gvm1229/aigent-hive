from __future__ import annotations

import argparse
import contextlib
import importlib.util
import io
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock


ROOT = Path(__file__).resolve().parents[3]
SCRIPT = ROOT / "scripts" / "test-lanes.py"
SPEC = importlib.util.spec_from_file_location("test_lanes", SCRIPT)
assert SPEC and SPEC.loader
MODULE = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = MODULE
SPEC.loader.exec_module(MODULE)


class TestLaneInventoryTests(unittest.TestCase):
    def test_manifest_assigns_each_conformance_module_once(self) -> None:
        lanes = MODULE.load_manifest()
        MODULE.validate_manifest(lanes)
        claimed = [
            module
            for lane in lanes.values()
            for module in lane["modules"]
        ]
        self.assertEqual(set(claimed), MODULE.expected_modules())
        self.assertEqual(len(claimed), len(set(claimed)))

    def test_each_lane_declares_release_metadata(self) -> None:
        for lane in MODULE.load_manifest().values():
            self.assertIsInstance(lane["owner"], str)
            self.assertTrue(lane["contract"])
            self.assertIsInstance(lane["release_gate"], bool)

    def test_changed_path_selection_is_purpose_based_and_unknown_is_full(self) -> None:
        names = list(MODULE.load_manifest())
        self.assertEqual(MODULE.lanes_for_paths(["docs/guide.md"], names), ["documentation"])
        self.assertEqual(
            MODULE.lanes_for_paths(["crates/hive-wiki/src/lib.rs"], names),
            ["security", "contract", "integration"],
        )
        self.assertEqual(MODULE.lanes_for_paths(["unknown.bin"], names), names)

    def test_nested_test_inventory_uses_full_module_path(self) -> None:
        modules = MODULE.expected_modules()
        self.assertIn(
            "tests.conformance.documentation.test_test_lanes",
            modules,
        )
        self.assertNotIn("tests.conformance.test_test_lanes", modules)

    def test_lane_execution_records_a_durable_result(self) -> None:
        lane = {"documentation": MODULE.load_manifest()["documentation"]}
        record = mock.Mock()
        record.data = {}
        with (
            mock.patch.object(MODULE, "load_manifest", return_value=lane),
            mock.patch.object(MODULE, "validate_manifest"),
            mock.patch.object(MODULE, "Run", return_value=record) as run_cls,
            mock.patch.object(MODULE, "run_lane", return_value={"name": "documentation"}),
        ):
            self.assertEqual(MODULE.main(["--lane", "documentation"]), 0)
        self.assertFalse(run_cls.call_args.kwargs["keep_evidence"])
        record.finish.assert_called_once_with(0, status=None)
        self.assertEqual(record.data["lanes"], [{"name": "documentation"}])

    def test_lane_execution_keep_evidence_opt_in(self) -> None:
        lane = {"documentation": MODULE.load_manifest()["documentation"]}
        record = mock.Mock()
        record.data = {}
        with (
            mock.patch.object(MODULE, "load_manifest", return_value=lane),
            mock.patch.object(MODULE, "validate_manifest"),
            mock.patch.object(MODULE, "Run", return_value=record) as run_cls,
            mock.patch.object(MODULE, "run_lane", return_value={"name": "documentation"}),
        ):
            self.assertEqual(MODULE.main(["--lane", "documentation", "--keep-evidence"]), 0)
        self.assertTrue(run_cls.call_args.kwargs["keep_evidence"])

    def test_failed_lane_is_kept_in_the_run_report(self) -> None:
        lane = {"documentation": MODULE.load_manifest()["documentation"]}
        record = mock.Mock()
        record.data = {}
        failure = MODULE.subprocess.CalledProcessError(1, ["python"])
        with (
            mock.patch.object(MODULE, "load_manifest", return_value=lane),
            mock.patch.object(MODULE, "validate_manifest"),
            mock.patch.object(MODULE, "Run", return_value=record),
            mock.patch.object(MODULE.subprocess, "run", side_effect=failure),
        ):
            self.assertEqual(MODULE.main(["--lane", "documentation"]), 2)
        record.finish.assert_called_once_with(2, status=None)
        [report] = record.data["lanes"]
        self.assertEqual((report["name"], report["status"]), ("documentation", "failed"))

    def test_passed_lane_reports_its_status(self) -> None:
        manifest = MODULE.load_manifest()["documentation"]
        with mock.patch.object(MODULE.subprocess, "run") as run:
            report = MODULE.run_lane("documentation", manifest, module_timings=False)
        run.assert_called_once()
        self.assertEqual(report["status"], "passed")

    def test_shards_hold_every_module_once_and_are_balanced(self) -> None:
        lanes = MODULE.load_manifest()
        MODULE.check_shards(lanes, 12)
        times = MODULE.load_times("posix")
        modules = lanes["contract"]["modules"]
        loads = [sum(times.get(name, MODULE.UNLISTED_SECONDS) for name in shard)
                 for shard in MODULE.split_modules(modules, 4, times)]
        self.assertLess(max(loads), 1.2 * sum(loads) / 4)
        self.assertEqual(MODULE.split_modules(modules, 1, times), [modules])

    def test_a_split_that_loses_a_module_is_refused(self) -> None:
        for broken in ([["a"], []], [["a", "b"], ["b"]]):
            with self.subTest(broken=broken), \
                    mock.patch.object(MODULE, "split_modules", return_value=broken), \
                    self.assertRaisesRegex(MODULE.LaneError, "every module once"):
                MODULE.check_shards({"x": {"modules": ["a", "b"]}}, 2)

    def test_recorded_times_name_existing_modules(self) -> None:
        for platform in ("posix", "nt"):
            self.assertLessEqual(set(MODULE.load_times(platform)), MODULE.expected_modules())

    def test_shard_and_serial_values_are_checked(self) -> None:
        self.assertEqual(MODULE.parse_shard("2/3"), (2, 3))
        for value in ("0/3", "4/3", "x/3", "3"):
            with self.subTest(value=value), self.assertRaises(argparse.ArgumentTypeError):
                MODULE.parse_shard(value)
        lanes = MODULE.load_manifest()
        lanes["security"]["serial"] = ["tests.conformance.contracts.test_setup"]
        with self.assertRaisesRegex(MODULE.LaneError, "only list its own modules"):
            MODULE.validate_manifest(lanes)

    def test_pieces_must_add_up_to_every_test(self) -> None:
        MODULE.check_piece_counts("m", ["shard 1/2: 2 of 3 tests\n", "x\nshard 2/2: 1 of 3 tests\n"])
        for outputs in (["shard 1/2: 2 of 3 tests"], ["shard 1/2: 2 of 3 tests", "crashed"],
                        ["shard 1/2: 2 of 3 tests", "shard 2/2: 1 of 4 tests"]):
            with self.subTest(outputs=outputs), self.assertRaises(MODULE.LaneError):
                MODULE.check_piece_counts("m", outputs)

    def parallel(self, sources: dict[str, str], times: dict[str, float], **lane):
        """Run real worker processes over throwaway modules."""
        with tempfile.TemporaryDirectory() as directory:
            for name, body in sources.items():
                (Path(directory) / f"{name}.py").write_text(
                    "import unittest\nclass T(unittest.TestCase):\n" + body, encoding="utf-8")
            printed = io.TextIOWrapper(io.BytesIO(), encoding="utf-8")
            with mock.patch.object(MODULE, "ROOT", Path(directory)), \
                    mock.patch.object(MODULE, "load_times", return_value=times), \
                    contextlib.redirect_stdout(printed):
                try:
                    report = MODULE.run_lane_parallel(
                        "demo", {"owner": "o", "release_gate": True, "modules": list(sources), **lane},
                        shard=(1, 1), jobs=2)
                except MODULE.LaneError as error:
                    report = error.report
                printed.flush()
                return report, printed.buffer.getvalue().decode("utf-8")

    def test_parallel_run_keeps_going_and_reports_every_failure(self) -> None:
        good = "  def test_a(self): pass\n  def test_b(self): pass\n  def test_c(self): pass\n"
        report, printed = self.parallel(
            {"good": good, "bad": "  def test_x(self): self.fail('no')\n", "worse": "  def test_y(self): 1/0\n"},
            {"good": 2 * MODULE.PIECE_SECONDS, "bad": 1, "worse": 1}, serial=["worse"])
        self.assertEqual(report["status"], "failed")
        self.assertEqual({row["module"] for row in report["modules"]}, {"good", "bad", "worse"})
        self.assertIn("+ passed good 1/2", printed)
        self.assertIn("+ passed good 2/2", printed)
        self.assertIn("FAIL: test_x", printed.split("+ failures:")[1])
        self.assertIn("ERROR: test_y", printed.split("+ failures:")[1])

    def test_parallel_run_passes_when_every_module_passes(self) -> None:
        report, printed = self.parallel({"one": "  def test_a(self): pass\n"}, {})
        self.assertEqual((report["status"], report["shard"], report["jobs"]), ("passed", "1/1", 2))
        self.assertIn("status=passed", printed)

    def test_parallel_run_records_the_time_of_each_test(self) -> None:
        body = "  def test_a(self): pass\n  def test_b(self): pass\n"
        report, printed = self.parallel({"whole": body, "split": body}, {"split": 2 * MODULE.PIECE_SECONDS})
        self.assertEqual(sorted(row["test"] for row in report["slowest_tests"]),
                         ["split.T.test_a", "split.T.test_b", "whole.T.test_a", "whole.T.test_b"])
        self.assertIn("+ slowest tests:", printed)
        many = [(float(index), f"m.T.test_{index}") for index in range(MODULE.SLOWEST_TESTS + 5)]
        text = "".join(f"{seconds:.3f}s     test_{int(seconds)} ({name})\n" for seconds, name in many)
        self.assertEqual(MODULE.test_seconds("Slowest test durations\n" + text + "\nRan 35 tests in 1.0s\n"), many)

    def test_only_the_new_options_select_the_parallel_run(self) -> None:
        lane = {"documentation": MODULE.load_manifest()["documentation"]}
        for arguments, expected in (([], None), (["--jobs", "3"], ((1, 1), 3)), (["--shard", "1/2"], ((1, 2), 7))):
            record = mock.Mock()
            record.data = {}
            with (
                self.subTest(arguments=arguments),
                mock.patch.object(MODULE, "load_manifest", return_value=lane),
                mock.patch.object(MODULE, "validate_manifest"),
                mock.patch.object(MODULE, "Run", return_value=record),
                mock.patch.object(MODULE.os, "cpu_count", return_value=7),
                mock.patch.object(MODULE, "run_lane", return_value={}) as serial,
                mock.patch.object(MODULE, "run_lane_parallel", return_value={}) as parallel,
            ):
                self.assertEqual(MODULE.main(["--lane", "documentation", *arguments]), 0)
            if expected is None:
                serial.assert_called_once()
                parallel.assert_not_called()
            else:
                serial.assert_not_called()
                self.assertEqual((parallel.call_args.kwargs["shard"], parallel.call_args.kwargs["jobs"]), expected)


if __name__ == "__main__":
    unittest.main()
