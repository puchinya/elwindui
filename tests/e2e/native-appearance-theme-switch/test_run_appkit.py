"""Tests for run-appkit.py: the NAT-11 judgement and the cleanup, against a simulated fixture (no
driver, no app, no OS change).

    python3 -m unittest discover -s tests/e2e/native-appearance-theme-switch

A run of the simulated fixture without a fault is PASS; each negative control adds one fault and
requires another result.
"""

import importlib.util
import struct
import tempfile
import unittest
import zlib
from pathlib import Path
from unittest import mock

HERE = Path(__file__).resolve().parent
_spec = importlib.util.spec_from_file_location("run_appkit", HERE / "run-appkit.py")
ra = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(ra)
ra.SETTLE = ra.SAMPLE_TIMEOUT = 0


def chunk(kind, data=b""):
    body = kind + data
    return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body))


SIGNATURE = b"\x89PNG\r\n\x1a\n"


def png(*data, header=(2, 2, 8, 6, 0, 0, 0)):
    """A 2x2 RGBA image whose chunks and CRCs are valid, with `data` as its IDAT chunks."""
    return (SIGNATURE + chunk(b"IHDR", struct.pack(">IIBBBBB", *header))
            + b"".join(chunk(b"IDAT", d) for d in data) + chunk(b"IEND"))


ROWS = (b"\0" + b"\x10\x20\x30\xff" * 2) * 2
IDAT = zlib.compress(ROWS)
PNG = png(IDAT)
HEADER = PNG[8:33]
UNDECODABLE = {
    "no_image_data": png(),
    "not_zlib": png(b"not zlib data"),
    "incomplete_stream": png(IDAT[:-5]),
    "missing_row": png(zlib.compress(ROWS[:9])),
    "extra_row": png(zlib.compress(ROWS + ROWS[:9])),
    "bad_row_filter": png(zlib.compress(b"\x05" + ROWS[1:])),
    "other_size": png(IDAT, header=(2, 3, 8, 6, 0, 0, 0)),
    "zero_size": png(zlib.compress(b""), header=(0, 0, 8, 6, 0, 0, 0)),
    "huge_size": png(IDAT, header=(2**32 - 1, 2**32 - 1, 16, 6, 0, 0, 0)),
    "bad_color_type": png(IDAT, header=(2, 2, 8, 5, 0, 0, 0)),
    "interlaced": png(IDAT, header=(2, 2, 8, 6, 0, 0, 1)),
    "no_header": SIGNATURE + chunk(b"IDAT", IDAT) + chunk(b"IEND"),
    "short_header": SIGNATURE + chunk(b"IHDR", b"\0" * 4) + chunk(b"IDAT", IDAT) + chunk(b"IEND"),
    # Everything is there and has a correct CRC, but not in the order that a decoder needs.
    "header_after_data": SIGNATURE + chunk(b"IDAT", IDAT) + HEADER + chunk(b"IEND"),
    "header_not_first": SIGNATURE + chunk(b"tEXt", b"a\0b") + PNG[8:],
    "two_headers": SIGNATURE + HEADER + PNG[8:],
    "split_data": SIGNATURE + HEADER + chunk(b"IDAT", IDAT[:7]) + chunk(b"tEXt", b"a\0b")
    + chunk(b"IDAT", IDAT[7:]) + chunk(b"IEND"),
    "end_with_data": PNG[:-12] + chunk(b"IEND", b"x"),
    "data_after_end": PNG + chunk(b"tEXt", b"a\0b"),
}


class FakeOs:
    """Stands in for `os_dark`; tells the fixture about a switch."""

    def __init__(self, faults):
        self.dark, self.faults, self.run = True, faults, None

    def __call__(self, value=None):
        if value is not None:
            if "restore" in self.faults and self.run and self.run.stopped:
                raise ra.Blocked("dark mode did not change")
            changed, self.dark = self.dark != value, value
            if changed and self.run and self.run.started:
                self.run.os_changed()
        return self.dark


class FakeRun(ra.Run):
    GROUPS = {"tabs": 1, "splitter": 2, "docking": 3}

    def __init__(self, out, os, faults):
        super().__init__(out)
        self.os, self.faults = os, faults
        self.setting, self.output, self.seq, self.calls = "System", "", 0, 0
        self.started = self.stopped = False

    def effective(self):
        return self.os.dark if self.setting == "System" else self.setting == "Dark"

    def perf(self, *groups):
        for group in groups:
            self.output += f"[perf] invalidation_request kind=Render group={group} caller=x.rs:1:1\n"

    def notify(self):
        self.calls += 1
        self.output += f"[appearance] observed calls={self.calls}\n"
        self.perf(*(g for c, g in self.GROUPS.items() if f"no_{c}_repaint" not in self.faults))

    def os_changed(self):
        if self.setting == "System":
            self.notify()
        elif "forced_notifies" in self.faults:
            self.notify()
        elif "forced_shape_repaint" in self.faults:
            self.perf(self.GROUPS["splitter"])

    # --- the surface of ra.Run that talks to the app ---
    def start(self):
        if "start" in self.faults:
            self.started = True
            raise ra.Blocked("appearance_follow shows no window")
        self.started, self.window = True, 1

    def stop(self):
        self.stopped = True
        if "stop_raises" in self.faults:
            raise OSError("driver missing")
        return "the fixture had to be killed" if "stop" in self.faults else None

    def alive(self):
        return True

    def text(self):
        return self.output

    def capture(self, path):
        if "capture_fails" in self.faults:
            return {"success": False}
        if "capture_truncated" in self.faults:
            path.write_bytes(PNG[:-4])
        elif bad := next((f for f in self.faults if f in UNDECODABLE), None):
            path.write_bytes(UNDECODABLE[bad])
        elif "capture_missing" not in self.faults:
            path.write_bytes(PNG)
        return {"success": True}

    def press(self, title):
        if title != "Sample":
            if "press_ignored" in self.faults:
                return
            before, self.setting = self.effective(), title
            self.output += f"[appearance] set={title}\n"
            if self.effective() != before:
                self.notify()
            return
        if "sample_missing" in self.faults and self.seq == 4:
            return
        self.seq += "sample_stale" not in self.faults or self.seq < 4
        dark = self.effective()
        if "effective_follows_os" in self.faults:
            dark = self.os.dark
        value = f"Some({str(dark).lower()})"
        side = 0 if self.effective() else 1
        fills = {c: f[side] for c, f in ra.FILLS.items()}
        if "splitter_color_stuck" in self.faults:
            fills["splitter"] = ra.FILLS["splitter"][1]
        self.output += (
            f"[sample] seq={self.seq} setting={self.setting} prefers_dark={value} calls={self.calls} "
            f"tabs=1 splitter=2 docking=3 splitter_fills=00000000,{fills['splitter']} "
            f"docking_fills={fills['docking']}\n")


class Nat11(unittest.TestCase):
    def run_row(self, *faults):
        with tempfile.TemporaryDirectory() as out:
            os = FakeOs(faults)
            os.run = run = FakeRun(Path(out), os, faults)
            session = {}
            with mock.patch.object(ra, "os_dark", os), mock.patch("builtins.print"):
                status, problems = ra.execute(run, session)
        self.assertTrue(run.stopped)
        if "restore" not in faults:
            self.assertTrue(session["restored_dark_mode"])
        return status, problems + [f"{s['step']}: {p}" for s in run.steps for p in s["problems"]]

    def assert_result(self, status, text, *faults):
        actual, problems = self.run_row(*faults)
        self.assertEqual(actual, status, problems)
        self.assertTrue(any(text in p for p in problems), problems)

    def test_clean_run_passes(self):
        self.assertEqual(self.run_row(), ("PASS", []))

    # An OS change that alters the effective value under a forced appearance without a notification.
    def test_effective_value_is_read_after_each_switch(self):
        self.assert_result("FAIL", "light-os-dark: effective value", "effective_follows_os")

    def test_every_chrome_must_repaint(self):
        self.assert_result("FAIL", "docking did not repaint", "no_docking_repaint")
        self.assert_result("FAIL", "splitter did not repaint", "no_splitter_repaint")
        self.assert_result("FAIL", "tabs did not repaint", "no_tabs_repaint")

    def test_only_the_tabs_repaint(self):
        self.assert_result("FAIL", "splitter did not repaint", "no_docking_repaint",
                           "no_splitter_repaint")

    def test_chrome_color_must_change(self):
        self.assert_result("FAIL", "splitter fills", "splitter_color_stuck")

    def test_forced_appearance_allows_no_repaint_from_any_caller(self):
        self.assert_result("FAIL", "light-os-dark: [perf] lines", "forced_shape_repaint")

    def test_forced_appearance_allows_no_notification(self):
        self.assert_result("FAIL", "light-os-dark: observed calls", "forced_notifies")

    def test_appearance_button_must_take_effect(self):
        self.assert_result("FAIL", "force-light: set records", "press_ignored")

    def test_missing_or_stale_sample_is_not_a_pass(self):
        self.assert_result("BLOCKED", "no new sample", "sample_missing")
        self.assert_result("FAIL", "sample seq", "sample_stale")

    def test_capture_must_exist_and_be_complete(self):
        for fault in ("capture_fails", "capture_missing", "capture_truncated",
                      "no_image_data",
                      "header_after_data", "split_data"):
            with self.subTest(fault):
                self.assert_result("BLOCKED", "no usable capture", fault)

    def test_failed_start_still_cleans_up(self):
        self.assert_result("BLOCKED", "shows no window", "start")

    def test_failed_cleanup_is_not_a_pass_and_still_restores(self):
        self.assert_result("BLOCKED", "killed", "stop")
        self.assert_result("BLOCKED", "cleanup", "stop_raises")

    def test_failed_restore_is_not_a_pass(self):
        self.assert_result("BLOCKED", "NOT restored", "restore")


class Captures(unittest.TestCase):
    def is_png(self, data):
        path = Path(self.enterContext(tempfile.TemporaryDirectory())) / "capture.png"
        path.write_bytes(data)
        return ra.is_png(path)

    def test_decodable_images_are_accepted(self):
        self.assertTrue(self.is_png(PNG))
        self.assertTrue(self.is_png(png(IDAT[:7], IDAT[7:])), "split into two IDAT chunks")

    def test_valid_chunks_without_a_decodable_image_are_rejected(self):
        for name, data in UNDECODABLE.items():
            with self.subTest(name):
                self.assertFalse(self.is_png(data))


class Processes(unittest.TestCase):
    """`Run.start` and `Run.stop` against real child processes."""

    def launch(self, *command):
        run = ra.Run(Path(self.enterContext(tempfile.TemporaryDirectory())))
        run.app = ra.subprocess.Popen(command)
        return run

    def test_start_failure_leaves_the_process_to_stop(self):
        run = ra.Run(Path(self.enterContext(tempfile.TemporaryDirectory())))
        with mock.patch.object(ra, "APP", "/usr/bin/true"), \
                mock.patch.object(ra, "driver", return_value={}), self.assertRaises(ra.Blocked):
            run.start()
        self.assertIsNotNone(run.app)

    def test_stop_confirms_the_exit(self):
        run = self.launch("/bin/sleep", "60")

        def terminate(*_):
            # Like the driver: the process counts as ended once its PID no longer exists.
            run.app.terminate()
            for _ in range(100):
                try:
                    ra.os.kill(run.app.pid, 0)
                except ProcessLookupError:
                    return {"success": True, "terminated": True, "forced": False}
                ra.time.sleep(0.02)
            return {"success": False, "terminated": False, "forced": True}
        with mock.patch.object(ra, "driver", terminate):
            self.assertIsNone(run.stop())
        self.assertFalse(run.alive())

    def test_stop_kills_a_process_that_the_driver_left_running(self):
        run = self.launch("/bin/sleep", "60")
        real_wait, waits = run.app.wait, iter([0.1, 5])
        run.app.wait = lambda timeout=None: real_wait(next(waits) if timeout else None)
        with mock.patch.object(ra, "driver", return_value={"success": False}):
            self.assertIn("killed", run.stop())
        self.assertFalse(run.alive())

    def test_a_raising_driver_still_ends_the_process(self):
        run = self.launch("/bin/sleep", "60")
        self.addCleanup(run.app.kill)
        real_wait, waits = run.app.wait, iter([0.1, 5])
        run.app.wait = lambda timeout=None: real_wait(next(waits) if timeout else None)
        with mock.patch.object(ra, "driver", side_effect=OSError("driver crashed")), \
                mock.patch.object(ra, "os_dark", FakeOs(())), \
                mock.patch.object(run, "start"), mock.patch.object(ra, "scenario"):
            status, problems = ra.execute(run, session := {})
        self.assertEqual(status, "BLOCKED")
        self.assertEqual(len(problems), 1, problems)
        self.assertIn("had to be killed", problems[0])
        self.assertIn("driver crashed", problems[0])
        self.assertTrue(session["restored_dark_mode"])
        self.assertEqual(run.app.returncode, -ra.signal.SIGKILL)
        with self.assertRaises(ProcessLookupError):  # reaped: the PID no longer exists
            ra.os.kill(run.app.pid, 0)


class Prepare(unittest.TestCase):
    def prepare(self, dirty="", build=0):
        def sh(*args):
            code = build if args[0] == "cargo" else 0
            out = dirty if args[:2] == ("git", "status") else ""
            return ra.subprocess.CompletedProcess(args, code, out, "")
        doctor = {"success": True, "accessibility": True, "screen_recording": True}
        out = Path(self.enterContext(tempfile.TemporaryDirectory()))
        (out / "app").write_bytes(b"app")
        session = {}
        with mock.patch.object(ra, "sh", sh), mock.patch.object(ra, "driver", return_value=doctor), \
                mock.patch.object(ra, "APP", out / "app"):
            ra.prepare(out, session)
        return session

    def test_records_the_build(self):
        session = self.prepare()
        self.assertEqual(session["build_exit"], 0)
        self.assertEqual(len(session["app_sha256"]), 64)

    def test_dirty_worktree_and_failed_build_are_blocked(self):
        for case in ({"dirty": " M x"}, {"build": 101}):
            with self.subTest(case), self.assertRaises(ra.Blocked):
                self.prepare(**case)


if __name__ == "__main__":
    unittest.main()
