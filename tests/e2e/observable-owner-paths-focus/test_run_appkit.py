"""Deterministic tests for run-appkit.py: the row judgements and the runner's reporting, against a
simulated `owner-paths-demo` (no driver, no app).

    python3 -m unittest discover -s tests/e2e/observable-owner-paths-focus

`FakeRunner` mirrors `examples/owner-paths-demo/src/main.rs` closely enough that a clean run
passes every row; each negative test injects one defect and requires that the affected row is not
PASS and that the run does not exit 0.
"""

from __future__ import annotations

import importlib.util
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
_spec = importlib.util.spec_from_file_location("run_appkit", HERE / "run-appkit.py")
ra = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(ra)

MAIN, POPUP = 1, 2


class FakeRunner:
    """The fixture's behaviour behind the same surface as `run_appkit.Runner`."""

    def __init__(self, run_dir: Path, wait_front: float, faults: set[str] | None = None):
        self.faults = faults or set()
        self.pid, self.wid = 0, 0
        self.row = None
        self.dead = False
        self.store = "store-A"
        self.cur, self.sel, self.env = "current-A", "selected-A", "env-A"
        self.pcur = self.psel = self.penv = None
        self.swaps = self.pokes = 0
        self.mounted = True
        self.evals = {k: 2 for k in ra.PATHS}
        self.report_evals = self.report_owners = "none"
        self.popup_open = False
        self.focus = None  # field id, "C", "D" or None
        self.focused = "none"
        self.req_seq = 0
        self.last_request = "0 none"
        self.events: list[tuple[int, str]] = []
        self.event_seq = 0
        self.hidden = True
        self.a_value = ""
        self.b_value = ""
        self.popup_cache: tuple[str, str] | None = None
        self.remounted = False
        self.stale_store_field: str | None = None

    # --- model ----------------------------------------------------------------------------------

    def _eval(self, *paths: str, n: int = 1) -> None:
        live = self.mounted or "eval_while_unmounted" in self.faults
        if not live:
            return
        for p in paths:
            if p in ("iflet", "match") and self.sel is None:
                continue
            self.evals[p] += n

    def _dup(self) -> int:
        return 2 if self.faults & {"duplicate_after_remount", "duplicate_after_reentry"} and \
            getattr(self, "_dup_armed", False) else 1

    def _write(self, path: str, value: str) -> None:
        if path == "store":
            self.store = value
            self._eval("store")
        elif path == "env":
            self.env = value
            self._eval("env")
        elif path == "nested":
            if "write_old_owner" in self.faults and self.pcur is not None:
                self.pcur = value
            else:
                self.cur = value
            self._eval("nested")
        else:
            self.sel = value
            self._eval("iflet", "match")

    def _value(self, fid: str) -> str:
        return {"f-store": self.stale_store_field or self.store, "f-env": self.env, "f-nested": self.cur,
                "f-iflet": self.sel or "", "f-match": self.sel or "",
                "f-A": self.a_value, "f-B": self.b_value}[fid]

    def _set_value(self, fid: str, value: str) -> None:
        if fid == "f-A":
            self.a_value = value
        elif fid == "f-B":
            self.b_value = value
        else:
            self._write({"f-store": "store", "f-env": "env", "f-nested": "nested",
                         "f-iflet": "iflet", "f-match": "match"}[fid], value)

    def _log(self, event: str) -> None:
        self.event_seq += 1
        self.events = (self.events + [(self.event_seq, event)])[-8:]

    def _name(self, focus) -> str | None:
        return {"f-A": "A", "f-B": "B", "C": "C", "D": "D"}.get(focus)

    def _move_focus(self, new) -> None:
        if new == self.focus:
            return
        old = self._name(self.focus)
        if old:
            self._log(f"-{old}")
            if self.focused == old:
                self.focused = "none"
        self.focus = new
        name = self._name(new)
        if name:
            self._log(f"+{name}")
            self.focused = name

    def _request(self, target: str) -> None:
        if "noop_request" in self.faults:
            return
        self.req_seq += 1
        missing = f"target_missing:{target}" in self.faults
        if missing:
            result = "missing"
        elif self.hidden:
            result = "false"
        else:
            self._move_focus("f-B" if target == "B" else "D")
            result = "true"
        self.last_request = f"{self.req_seq} {target} -> {result}"

    def _swap(self) -> None:
        self.swaps += 1
        x = chr(ord("A") + self.swaps % 26)
        self.pcur, self.cur = self.cur, f"current-{x}"
        reentry = self.sel is None
        self.psel, self.sel = self.sel, f"selected-{x}"
        self.penv, self.env = self.env, f"env-{x}"
        self._eval("env", "nested")
        if reentry:
            self._eval("iflet", "match", n=2)
            self._dup_armed = "duplicate_after_reentry" in self.faults or \
                getattr(self, "_dup_armed", False)
        else:
            self._eval("iflet", "match")
        if "missing_iflet_field_after_swap" in self.faults:
            self.faults.add("hide_iflet_field")

    def _press(self, desc: str) -> None:
        if f"noop:{desc}" in self.faults:
            return
        if desc == "Swap owners":
            self._swap()
        elif desc == "Poke old owners":
            self.pokes += 1
            stale = f"STALE-{self.pokes}"
            self.pcur = stale if self.pcur is not None else None
            self.psel = stale if self.psel is not None else None
            self.penv = stale if self.penv is not None else None
            if "stale_label_on_poke" in self.faults:
                self.cur = stale
                self._eval("nested")
            if "cleared_selected_still_subscribed" in self.faults and self.sel is None \
                    and self.psel is not None:
                self.evals["iflet"] += 1
                self.evals["match"] += 1
        elif desc == "Clear selected":
            self.psel, self.sel = self.sel, None
        elif desc == "Bump store":
            if "stale_store_field_after_remount" in self.faults and self.remounted:
                self.stale_store_field = self.store
            self.store += "+"
            self._eval("store")
        elif desc == "Toggle mounted":
            self.mounted = not self.mounted
            if self.mounted:
                self.remounted = True
                self._eval(*ra.PATHS, n=2)
                if "duplicate_after_remount" in self.faults:
                    self._dup_armed = True
        elif desc == "Rename owners":
            self.cur += "*"
            self.env += "*"
            if self.sel is not None:
                self.sel += "*"
            self._eval("env", "nested", "iflet", "match", n=self._dup())
        elif desc == "Report":
            self.report_evals = ";".join(f"{k}:{self.evals[k]}" for k in ra.PATHS)
            dash = lambda v: "-" if v is None else v  # noqa: E731
            self.report_owners = (f"cur:{self.cur};sel:{self.sel or 'none'};env:{self.env};"
                                  f"pcur:{dash(self.pcur)};psel:{dash(self.psel)};"
                                  f"penv:{dash(self.penv)}")
        elif desc == "Toggle hidden container":
            self.hidden = not self.hidden
        elif desc == "Request focus for D":
            self._request("D")

    # --- runner surface -------------------------------------------------------------------------

    def alive(self) -> bool:
        return not self.dead

    def launch(self) -> None:
        if "launch_fail" in self.faults:
            raise ra.Blocked("driver launch failed: simulated")
        if "launch_error" in self.faults:
            raise RuntimeError("simulated driver crash during launch")
        self.pid, self.wid = 4242, MAIN

    def terminate(self) -> None:
        if "terminate_raises" in self.faults:
            raise RuntimeError("simulated terminate failure")

    def ensure_front(self, wid=None) -> None:
        if not self.front(wid):
            raise ra.Blocked("the demo window could not be brought to the front")

    def front(self, wid=None) -> bool:
        # As on AppKit: a popup never becomes main, and while it is open the main window
        # is not the AX-focused window either.
        return wid != POPUP and not self.popup_open

    def popup_key(self, name: str, popup: int) -> None:
        self._check_alive()
        if popup == POPUP and name == "escape" and "escape_noop" not in self.faults:
            self.popup_open = False
            self.popup_cache = None

    def _check_alive(self) -> None:
        if self.dead:
            raise ra.Blocked("the demo process exited")

    def _maybe_crash(self) -> None:
        if f"crash_at:{self.row}" in self.faults:
            self.dead = True
            raise ra.Blocked("the demo process exited")

    def state(self, wid=None) -> dict:
        self._check_alive()
        if wid == POPUP:
            if "popup_unreadable" in self.faults:
                raise ra.Blocked("popup tree unreadable")
            env, cur = self.popup_cache or (self.env, self.cur)
            value = f"popup={self.store}|{env}|{cur}"
            return {"status": {"popup": value.split("=", 1)[1]},
                    "statics": [{"value": value, "x": 0, "y": 0, "w": 100, "h": 20}],
                    "fields": []}
        statics, fields = [], []

        def text(value, y):
            statics.append({"value": value, "x": 260, "y": y, "w": 200, "h": 20})

        def field(fid, y):
            fields.append({"id": fid, "value": self._value(fid), "focused": self.focus == fid,
                           "x": 10, "y": y - 2, "w": 200, "h": 24})

        text("1. Observable owner paths", 0)
        text(f"evals={self.report_evals}", 60)
        text(f"owners={self.report_owners}", 80)
        if self.mounted:
            rows = [("store", self.store), ("env", self.env), ("nested", self.cur)]
            for i, (key, value) in enumerate(rows):
                field(f"f-{key}", 110 + 30 * i)
                text(f"{key}={value}", 110 + 30 * i)
            if self.sel is None:
                text("iflet=none", 200)
                text("match=none", 230)
            else:
                if "hide_iflet_field" not in self.faults:
                    field("f-iflet", 200)
                text(f"iflet={self.sel}", 200)
                field("f-match", 230)
                text(f"match={self.sel}", 230)
            text(ra.POPUP_TARGET, 260)
        else:
            text("block=unmounted", 110)
        text(ra.SECTION2, 300)
        field("f-A", 330)
        text("[C]", 330)
        if not self.hidden:
            field("f-B", 360)
            text("[D]", 360)
        targets = ",".join(f"{t}:{'missing' if f'target_missing:{t}' in self.faults else 'ok'}"
                           for t in ("B", "D"))
        log = " ".join(f"{s}:{e}" for s, e in self.events)
        for i, line in enumerate([f"focused={self.focused}",
                                  f"last_request={self.last_request}",
                                  f"hidden={'Collapsed' if self.hidden else 'Visible'}",
                                  f"focus_log={log}", f"targets={targets}"]):
            text(line, 400 + 20 * i)
        status = {}
        for s in statics:
            key, sep, rest = s["value"].partition("=")
            if sep:
                status.setdefault(key, rest)
        return {"status": status, "statics": statics, "fields": fields}

    def button(self, description: str) -> str:
        self._check_alive()
        return f"b-{description}"

    def windows(self) -> list[int]:
        if f"windows_raise:{self.row}" in self.faults:
            raise RuntimeError("simulated list-windows failure")
        return [MAIN] + ([POPUP] if self.popup_open else [])

    def click(self, identifier: str) -> None:
        self._check_alive()
        self._maybe_crash()
        if identifier.startswith("b-"):
            self._press(identifier[2:])
        else:
            self._move_focus(identifier)

    def secondary_click_at(self, x: float, y: float) -> None:
        if self.mounted and 255 <= y <= 285:
            self.popup_open = True
            if "popup_env_cached" in self.faults:
                self.popup_cache = (self.env, self.cur)

    def ax_press(self, identifier: str) -> None:
        self._press(identifier[2:])

    def key(self, name: str, wid=None) -> None:
        self._check_alive()
        if wid == POPUP:
            if name == "escape":
                self.popup_open = False
                self.popup_cache = None
            return
        if name == "backspace" and self.focus and self.focus.startswith("f-"):
            self._set_value(self.focus, self._value(self.focus)[:-1])
        elif name == "tab":
            order = [f["id"] for f in self.state()["fields"] if f["id"] not in ("f-A", "f-B")]
            order += ["f-A", "C"] + ([] if self.hidden else ["f-B", "D"])
            i = order.index(self.focus) if self.focus in order else -1
            self._move_focus(order[(i + 1) % len(order)])
        elif name == "enter":
            if self.focus == "f-A" and "enter_noop_A" not in self.faults:
                self._request("B")
            elif self.focus == "C":
                self._request("D")

    def type_into(self, field_id: str, text: str) -> None:
        if self.focus != field_id:
            raise ra.Blocked(f"typing into {field_id}: focus not confirmed")
        for ch in text:
            self._set_value(field_id, self._value(field_id) + ch)

    def capture(self, name: str, wid=None) -> bool:
        if f"capture_raises:{self.row}" in self.faults:
            raise ra.Blocked("simulated capture-window failure")
        return "capture_fail" not in self.faults


def run(faults: set[str] | None = None, rows: str | None = None,
        session: dict | None = None) -> tuple[int, list[dict]]:
    holder: dict = {}

    def make(run_dir, wait_front):
        holder["r"] = FakeRunner(run_dir, wait_front, set(faults or ()))
        return holder["r"]

    original = ra.ROWS.copy()

    def wrap(name, fn):
        def wrapped(r, m, notes):
            r.row = name
            result = fn(r, m, notes)
            if f"die_after_row:{name}" in r.faults:
                r.dead = True  # the process exits after the row's last read, before capture
            return result
        return wrapped

    ra.ROWS.update({name: wrap(name, fn) for name, fn in original.items()})
    try:
        with tempfile.TemporaryDirectory() as tmp:
            argv = ["--rows", rows] if rows else []
            code = ra.main(argv, make_runner=make, run_root=Path(tmp))
            results = []
            import json
            for path in Path(tmp).rglob("results.json"):
                results = json.loads(path.read_text())
                if session is not None:
                    session.update(json.loads((path.parent / "session.json").read_text()))
    finally:
        ra.ROWS.clear()
        ra.ROWS.update(original)
    return code, results


def status_of(results: list[dict], row: str) -> str:
    return next(r["status"] for r in results if r["row"] == row)


class CleanRun(unittest.TestCase):
    def test_every_row_passes_against_a_correct_fixture(self):
        code, results = run()
        self.assertEqual([r["row"] for r in results], ra.ROW_ORDER)
        failing = [(r["row"], r["status"], [n for n in r["notes"] if not n.startswith("ok: ")])
                   for r in results if r["status"] != "PASS"]
        self.assertEqual(failing, [])
        self.assertEqual(code, 0)


class InjectedDefects(unittest.TestCase):
    def assert_not_pass(self, fault: str, row: str, expected: str | None = None):
        code, results = run({fault})
        status = status_of(results, row)
        self.assertNotEqual(status, "PASS", f"{fault}: {row} must not pass")
        if expected:
            self.assertEqual(status, expected)
        self.assertNotEqual(code, 0)

    def test_noop_bump_fails_op03(self):
        self.assert_not_pass("noop:Bump store", "OP-03", "FAIL")

    def test_missing_field_fails_op04(self):
        self.assert_not_pass("missing_iflet_field_after_swap", "OP-04")

    def test_post_swap_write_to_old_owner_fails_op04(self):
        self.assert_not_pass("write_old_owner", "OP-04", "FAIL")

    def test_stale_status_after_poke_fails_op05(self):
        self.assert_not_pass("stale_label_on_poke", "OP-05", "FAIL")

    def test_noop_poke_fails_op05(self):
        self.assert_not_pass("noop:Poke old owners", "OP-05", "FAIL")

    def test_duplicate_subscription_after_reentry_fails_op06(self):
        self.assert_not_pass("duplicate_after_reentry", "OP-06", "FAIL")

    def test_popup_that_escape_does_not_close_fails_op08(self):
        self.assert_not_pass("escape_noop", "OP-08", "FAIL")

    def test_interrupted_op08_does_not_block_the_following_rows(self):
        code, results = run({"popup_unreadable"})
        status = {r["row"]: r["status"] for r in results}
        self.assertEqual(status["OP-08"], "BLOCKED")
        self.assertTrue(all(v == "PASS" for k, v in status.items() if k != "OP-08"), status)
        self.assertNotEqual(code, 0)

    def test_popup_env_and_nested_read_only_at_open_fail_op08(self):
        self.assert_not_pass("popup_env_cached", "OP-08", "FAIL")

    def test_cleared_selected_still_driving_the_view_fails_op06(self):
        self.assert_not_pass("cleared_selected_still_subscribed", "OP-06", "FAIL")

    def test_stale_store_field_after_remount_fails_op07(self):
        self.assert_not_pass("stale_store_field_after_remount", "OP-07", "FAIL")

    def test_evaluation_while_unmounted_fails_op07(self):
        self.assert_not_pass("eval_while_unmounted", "OP-07", "FAIL")

    def test_duplicate_subscription_after_remount_fails_op07(self):
        self.assert_not_pass("duplicate_after_remount", "OP-07", "FAIL")

    def test_noop_toggle_mounted_fails_op07(self):
        self.assert_not_pass("noop:Toggle mounted", "OP-07", "FAIL")

    def test_noop_enter_in_a_fails_fr01(self):
        self.assert_not_pass("enter_noop_A", "FR-01", "FAIL")

    def test_noop_request_button_fails_fr02b(self):
        # FR-02 leaves `D -> false` behind; FR-02b must not reuse it.
        self.assert_not_pass("noop:Request focus for D", "FR-02b", "FAIL")

    def test_missing_focus_target_is_not_a_refusal(self):
        self.assert_not_pass("target_missing:D", "FR-02", "BLOCKED")

    def test_failed_capture_is_not_pass(self):
        code, results = run({"capture_fail"})
        self.assertTrue(all(r["status"] != "PASS" for r in results))
        self.assertTrue(all(any("capture failed" in n for n in r["notes"]) for r in results))
        self.assertEqual(code, 1)

    def test_launch_failure_blocks_every_requested_row(self):
        code, results = run({"launch_fail"})
        self.assertEqual([r["row"] for r in results], ra.ROW_ORDER)
        self.assertTrue(all(r["status"] == "BLOCKED" for r in results))
        self.assertEqual(code, 1)

    def test_process_exit_blocks_the_row_and_skips_the_rest(self):
        code, results = run({"crash_at:OP-03"})
        self.assertEqual(status_of(results, "OP-03"), "BLOCKED")
        later = ra.ROW_ORDER[ra.ROW_ORDER.index("OP-03") + 1:]
        self.assertEqual([status_of(results, row) for row in later], ["NOT RUN"] * len(later))
        self.assertEqual(code, 1)

    def test_process_exit_after_the_rows_last_read_is_not_pass(self):
        code, results = run({"die_after_row:OP-01"}, rows="OP-01")
        self.assertEqual(results[0]["status"], "BLOCKED")
        self.assertEqual(results[0]["image"], "")
        self.assertEqual(code, 1)

    def test_process_exit_after_a_row_marks_the_rest_not_run(self):
        code, results = run({"die_after_row:OP-02"})
        self.assertEqual(status_of(results, "OP-01"), "PASS")
        self.assertEqual(status_of(results, "OP-02"), "BLOCKED")
        later = ra.ROW_ORDER[ra.ROW_ORDER.index("OP-02") + 1:]
        self.assertEqual([status_of(results, row) for row in later], ["NOT RUN"] * len(later))
        self.assertEqual(code, 1)

    def test_capture_exception_keeps_earlier_rows_and_blocks_the_row(self):
        code, results = run({"capture_raises:OP-02"})
        self.assertEqual([r["row"] for r in results], ra.ROW_ORDER)
        self.assertEqual(status_of(results, "OP-01"), "PASS")
        self.assertEqual(status_of(results, "OP-02"), "BLOCKED")
        self.assertEqual(status_of(results, "OP-03"), "PASS")
        self.assertEqual(code, 1)

    def test_cleanup_exception_keeps_earlier_rows_and_blocks_the_row(self):
        code, results = run({"windows_raise:OP-02"})
        self.assertEqual([r["row"] for r in results], ra.ROW_ORDER)
        self.assertEqual(status_of(results, "OP-01"), "PASS")
        self.assertEqual(status_of(results, "OP-02"), "BLOCKED")
        self.assertEqual(code, 1)

    def test_unexpected_launch_error_blocks_every_requested_row(self):
        code, results = run({"launch_error"})
        self.assertEqual([r["row"] for r in results], ra.ROW_ORDER)
        self.assertTrue(all(r["status"] == "BLOCKED" for r in results))
        self.assertEqual(code, 1)

    def test_terminate_failure_still_writes_the_evidence(self):
        session: dict = {}
        code, results = run({"terminate_raises"}, session=session)
        self.assertEqual([r["status"] for r in results], ["PASS"] * len(ra.ROW_ORDER))
        self.assertIn("terminate_error", session)

    def test_a_blocked_row_never_counts_as_success(self):
        results = [{"row": "OP-01", "status": "PASS"}, {"row": "OP-02", "status": "BLOCKED"}]
        self.assertEqual(ra.exit_code(results, ["OP-01", "OP-02"]), 1)
        self.assertEqual(ra.exit_code(results[:1], ["OP-01", "OP-02"]), 1)


class RowSelection(unittest.TestCase):
    def test_unknown_row_is_rejected(self):
        with self.assertRaises(ValueError):
            ra.select_rows("OP-01,OP-99")
        self.assertEqual(run(rows="OP-99")[0], 2)

    def test_empty_selection_is_rejected(self):
        with self.assertRaises(ValueError):
            ra.select_rows(" , ")

    def test_a_row_without_its_prerequisites_is_rejected(self):
        with self.assertRaises(ValueError):
            ra.select_rows("OP-03")
        with self.assertRaises(ValueError):
            ra.select_rows("FR-01,FR-03")

    def test_leading_runs_of_each_group_are_accepted(self):
        self.assertEqual(ra.select_rows("FR-01,OP-02,OP-01"), ["OP-01", "OP-02", "FR-01"])
        code, results = run(rows="OP-01,OP-02,FR-01")
        self.assertEqual([r["row"] for r in results], ["OP-01", "OP-02", "FR-01"])
        self.assertEqual(code, 0)


if __name__ == "__main__":
    unittest.main()
