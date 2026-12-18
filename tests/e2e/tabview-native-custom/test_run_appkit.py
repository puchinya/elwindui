"""Deterministic tests for run-appkit.py: the row judgements and the runner's reporting, against
simulated `custom-controls-demo` and `notepad` apps (no driver, no app).

    python3 -m unittest discover -s tests/e2e/tabview-native-custom

`FakeApp` behaves like the AppKit fixtures closely enough that a clean run passes every row (focus
rests on the content group after a switch, and Tab does not move it into an editor); each negative
test injects one defect and requires that the affected row is not PASS and that the run does not
exit 0.
"""

from __future__ import annotations

import importlib.util
import json
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
_spec = importlib.util.spec_from_file_location("run_appkit", HERE / "run-appkit.py")
ra = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(ra)

GROUP = ("group",)


class FakeApp:
    """One fixture app behind the same surface as `run_appkit.Runner`."""

    def __init__(self, name: str, faults: set[str]):
        self.name = name
        self.faults = faults
        self.row = None
        self.pid = self.wid = 0
        self.dead = False
        self.sel = 0
        self.docs = [{"id": "25", "value": ""}]
        self.next_id = 63
        self.focus = GROUP

    def _f(self, fault: str) -> bool:
        return fault in self.faults or f"{fault}:{self.row}" in self.faults

    # --- lifecycle ----------------------------------------------------------------------------

    def launch(self) -> None:
        if f"launch_fail:{self.name}" in self.faults:
            raise ra.Blocked("driver launch failed (exit 1): simulated")
        self.pid, self.wid = 4242, 1

    def alive(self) -> bool:
        return not self.dead

    def ensure_front(self) -> None:
        pass

    def terminate(self) -> dict:
        if self.name == "notepad" and "terminate_raises" in self.faults:
            raise RuntimeError("simulated terminate failure")
        if self.name == "notepad" and "terminate_fail" in self.faults:
            return {"success": False, "error": "simulated"}
        if self.name == "notepad" and "terminate_forced" in self.faults:
            return {"success": True, "terminated": True, "forced": True}
        return {"success": True, "terminated": True, "forced": False}

    def _check(self) -> None:
        if self.dead:
            raise ra.Blocked(f"{self.name} exited")
        if self._f("crash_at"):
            self.dead = True
            raise ra.Blocked(f"{self.name} exited")

    # --- AX -----------------------------------------------------------------------------------

    def nodes(self) -> list[dict]:
        self._check()
        if self._f("invalid_json"):
            raise ra.Blocked("driver dump-tree failed (exit 0): not JSON")
        if self._f("runtime_error"):
            raise RuntimeError("simulated driver crash")
        if self.name == "ccd":
            out = [{"role": "AXWindow"}]
            for i, name in enumerate(ra.CCD_PAGES):
                out.append({"role": "AXRadioButton", "subrole": "AXTabButton",
                            "identifier": f"t{i}", "description": name,
                            "value": "1" if i == self.sel else "0"})
            titles = list(ra.CCD_PAGES.values())
            shown = titles if "ccd_leak" in self.faults else [titles[self.sel]]
            out += [{"role": "AXStaticText", "value": t} for t in shown]
            return out
        unknown = self._f("focus_unknown")
        if getattr(self, "flap", False):
            # Every tree read after the stale key read reports the other element.
            self.focus = GROUP if self.focus != GROUP else ("editor", self.docs[self.sel]["id"])
        out = [{"role": "AXGroup", "identifier": "",
                "focused": self.focus == GROUP and not unknown}]
        for i, _ in enumerate(self.docs):
            out.append({"role": "AXRadioButton", "subrole": "AXTabButton",
                        "identifier": f"tab{i}", "description": f"Untitled {i + 1}",
                        "value": "1" if i == self.sel else "0"})
        out.append({"role": "AXButton", "description": "New document", "identifier": "b-new"})
        shown = self.docs if "hidden_editor_exposed" in self.faults else [self.docs[self.sel]]
        for doc in shown:
            out.append({"role": "AXTextField", "identifier": doc["id"], "value": doc["value"],
                        "focused": self.focus == ("editor", doc["id"]) and not unknown})
        return out

    # --- input --------------------------------------------------------------------------------

    def _select(self, i: int) -> None:
        if i == self.sel:
            return
        old = self.docs[self.sel]["id"]
        if self.focus == ("editor", old) and "focus_stays_hidden" not in self.faults:
            self.focus = GROUP  # the host takes first responder before the page is hidden
        self.sel = i
        if "editor_recreated" in self.faults:
            self.docs[i]["id"] = str(self.next_id)
            self.next_id += 1

    def click(self, identifier: str) -> None:
        self._check()
        if self.name == "ccd":
            i = int(identifier[1:])
            if "ccd_click_swaps" in self.faults and i in (0, 1):
                i = 1 - i
            self.sel = i
            return
        if identifier.startswith("tab"):
            self._select(int(identifier[3:]))
        elif identifier == "b-new":
            if "new_doc_noop" in self.faults:
                return
            self.docs.append({"id": str(self.next_id), "value": ""})
            self.next_id += 1
            self._select(len(self.docs) - 1)
        else:
            others = [d["id"] for d in self.docs if d["id"] != identifier]
            if "click_hits_hidden" in self.faults and others:
                self.focus = ("editor", others[0])
            else:
                self.focus = ("editor", identifier)

    def key(self, name: str, modifiers: str = "") -> dict:
        self._check()
        if name == "tab":
            if "tab_into_hidden" in self.faults and self.sel != 0:
                self.focus = ("editor", self.docs[0]["id"])
            elif "tab_into_doc2" in self.faults:
                self.focus = ("editor", self.docs[self.sel]["id"])
            elif modifiers == "shift" and self.faults & {"stale_shift_tab", "flapping_focus"}:
                # As observed on AppKit: Shift+Tab moves into the visible editor, but press-key
                # reads the focus before the move has settled.
                self.focus = ("editor", self.docs[self.sel]["id"])
                self.flap = "flapping_focus" in self.faults
                return {"role": "AXGroup", "identifier": ""}
        if self._f("focus_unknown"):
            return {"role": "", "identifier": ""}
        if self.focus == GROUP:
            return {"role": "AXGroup", "identifier": ""}
        return {"role": "AXTextField", "identifier": self.focus[1]}

    def type_text(self, text: str) -> None:
        self._check()
        if self._f("drop_typing"):
            return
        if self.focus == GROUP:
            if "group_types_into_doc" in self.faults:
                self.docs[self.sel]["value"] += text
            return
        for doc in self.docs:
            if doc["id"] == self.focus[1]:
                doc["value"] += text

    def capture(self, name: str) -> bool:
        return "capture_fail" not in self.faults and f"capture_fail:{name}" not in self.faults


def run(faults: set[str] | None = None, rows: str | None = None,
        session: dict | None = None) -> tuple[int, list[dict]]:
    apps: list[FakeApp] = []

    def make(name, run_dir, wait_front):
        apps.append(FakeApp(name, set(faults or ())))
        return apps[-1]

    original = ra.ROWS.copy()

    def wrap(name, fn):
        def wrapped(r, ctx, notes):
            r.row = name
            return fn(r, ctx, notes)
        return wrapped

    ra.ROWS.update({name: wrap(name, fn) for name, fn in original.items()})
    try:
        with tempfile.TemporaryDirectory() as tmp:
            argv = ["--rows", rows] if rows else []
            code = ra.main(argv, make_runner=make, run_root=Path(tmp))
            results: list[dict] = []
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


def statuses(results: list[dict]) -> dict:
    return {r["row"]: r["status"] for r in results}


class CleanRun(unittest.TestCase):
    def test_every_row_passes_against_a_correct_fixture(self):
        code, results = run()
        failing = [(r["row"], r["status"], [n for n in r["notes"] if not n.startswith("ok: ")])
                   for r in results if r["row"] in ra.ROW_ORDER and r["status"] != "PASS"]
        self.assertEqual(failing, [])
        self.assertEqual([r["row"] for r in results], ra.ROW_ORDER + list(ra.UNCOVERED))
        self.assertTrue(all(r["image"] for r in results if r["row"] in ra.ROW_ORDER))
        self.assertEqual(code, 0)

    def test_uncovered_conditions_are_always_reported_not_run(self):
        _, results = run()
        self.assertEqual({k: status_of(results, k) for k in ra.UNCOVERED},
                         {k: "NOT RUN" for k in ra.UNCOVERED})

    def test_tab_moving_focus_into_the_visible_editor_is_accepted(self):
        # Markers then land in document 2, which is correct.
        code, results = run({"tab_into_doc2"})
        self.assertEqual(status_of(results, "CT-06"), "PASS")
        self.assertEqual(code, 0)

    def test_stale_press_key_read_settled_by_two_tree_reads_is_accepted(self):
        code, results = run({"stale_shift_tab"})
        self.assertEqual(status_of(results, "CT-06"), "PASS")
        notes = next(r["notes"] for r in results if r["row"] == "CT-06")
        self.assertTrue(any(n.startswith("note: shift+tab") for n in notes), notes)
        self.assertTrue(any("delivered to doc 2" in n for n in notes), notes)
        self.assertEqual(code, 0)

    def test_ct06_alone_prepares_its_own_second_document_text(self):
        code, results = run(rows="CT-06")
        self.assertEqual([r["row"] for r in results if r["row"] in ra.ROW_ORDER],
                         ["NP-01", "CT-06"])
        self.assertEqual(status_of(results, "CT-06"), "PASS")
        notes = next(r["notes"] for r in results if r["row"] == "CT-06")
        self.assertTrue(any("DOC2-CT06" in n for n in notes), notes)
        self.assertEqual(code, 0)


class InjectedDefects(unittest.TestCase):
    def assert_not_pass(self, faults, row: str, expected: str | None = None, rows=None):
        code, results = run(set(faults) if not isinstance(faults, str) else {faults}, rows=rows)
        status = status_of(results, row)
        self.assertNotEqual(status, "PASS", f"{faults}: {row} must not pass")
        if expected:
            self.assertEqual(status, expected, results)
        self.assertNotEqual(code, 0)
        return results

    # CT-05
    def test_other_page_exposed_fails_ct05_ccd(self):
        self.assert_not_pass("ccd_leak", "CT-05-ccd", "FAIL")

    def test_header_click_selecting_another_tab_fails_ct05_ccd(self):
        self.assert_not_pass("ccd_click_swaps", "CT-05-ccd", "FAIL")

    def test_click_landing_on_the_hidden_editor_fails_ct05_np(self):
        self.assert_not_pass("click_hits_hidden", "CT-05-np")

    def test_missing_per_selection_image_blocks_the_row(self):
        self.assert_not_pass("capture_fail:CT-05-np-doc1", "CT-05-np", "BLOCKED")
        self.assert_not_pass("capture_fail:CT-05-ccd-Inspector", "CT-05-ccd", "BLOCKED")

    # NP-01 / G-AX
    def test_hidden_editor_still_exposed_fails_and_blocks_dependents(self):
        results = self.assert_not_pass("hidden_editor_exposed", "NP-01", "FAIL")
        for row in ("CT-05-np", "G-AX", "CT-06"):
            self.assertEqual(status_of(results, row), "BLOCKED")

    def test_recreated_editor_fails_g_ax(self):
        self.assert_not_pass("editor_recreated", "G-AX", "FAIL")

    def test_noop_new_document_fails_np01_and_blocks_dependents(self):
        results = self.assert_not_pass("new_doc_noop", "NP-01", "FAIL")
        for row in ("CT-05-np", "G-AX", "CT-06"):
            self.assertEqual(status_of(results, row), "BLOCKED")
        self.assertEqual(status_of(results, "CT-05-ccd"), "PASS")

    # CT-06
    def test_tab_into_the_hidden_editor_fails_ct06(self):
        self.assert_not_pass("tab_into_hidden", "CT-06", "FAIL")

    def test_unknown_focus_blocks_ct06(self):
        self.assert_not_pass("focus_unknown:CT-06", "CT-06", "BLOCKED")

    def test_focus_left_on_the_hidden_editor_is_not_pass(self):
        self.assert_not_pass("focus_stays_hidden", "CT-06")

    def test_focus_that_does_not_settle_blocks_ct06(self):
        self.assert_not_pass("flapping_focus", "CT-06", "BLOCKED")

    def test_dropped_typing_fails_the_positive_control(self):
        self.assert_not_pass("drop_typing:CT-06", "CT-06", "FAIL")

    def test_marker_landing_in_doc2_while_focus_is_elsewhere_fails_ct06(self):
        self.assert_not_pass("group_types_into_doc", "CT-06", "FAIL")

    # Reporting
    def test_failed_capture_is_never_pass(self):
        code, results = run({"capture_fail"})
        self.assertTrue(all(r["status"] != "PASS" for r in results))
        self.assertEqual(code, 1)

    def test_unclean_terminate_blocks_that_apps_rows(self):
        for fault in ("terminate_fail", "terminate_forced", "terminate_raises"):
            session: dict = {}
            code, results = run({fault}, session=session)
            st = statuses(results)
            self.assertEqual(st["CT-05-ccd"], "PASS", fault)
            for row in ("NP-01", "CT-05-np", "G-AX", "CT-06"):
                self.assertEqual(st[row], "BLOCKED", fault)
            self.assertIn("notepad", session["terminate"])
            self.assertEqual(code, 1, fault)

    def test_process_exit_blocks_the_row_and_skips_the_rest(self):
        code, results = run({"crash_at:G-AX"})
        st = statuses(results)
        self.assertEqual(st["CT-05-np"], "PASS")
        self.assertEqual(st["G-AX"], "BLOCKED")
        self.assertEqual(st["CT-06"], "NOT RUN")
        self.assertEqual(code, 1)

    def test_driver_invalid_json_blocks_only_that_row(self):
        code, results = run({"invalid_json:CT-05-np"})
        st = statuses(results)
        self.assertEqual(st["CT-05-np"], "BLOCKED")
        self.assertEqual(st["G-AX"], "PASS")
        self.assertEqual(code, 1)

    def test_runner_exception_blocks_the_row(self):
        code, results = run({"runtime_error:NP-01"})
        st = statuses(results)
        self.assertEqual(st["NP-01"], "BLOCKED")
        self.assertEqual(st["CT-06"], "BLOCKED")
        self.assertEqual(code, 1)

    def test_launch_failure_blocks_that_apps_rows(self):
        code, results = run({"launch_fail:notepad"})
        st = statuses(results)
        self.assertEqual(st["CT-05-ccd"], "PASS")
        self.assertTrue(all(st[r] == "BLOCKED" for r in ("NP-01", "CT-05-np", "G-AX", "CT-06")))
        self.assertEqual(code, 1)

    def test_exit_code_needs_every_row_passed_with_an_image(self):
        ok = {"row": "NP-01", "status": "PASS", "image": "NP-01.png"}
        self.assertEqual(ra.exit_code([ok], ["NP-01"]), 0)
        self.assertEqual(ra.exit_code([dict(ok, image="")], ["NP-01"]), 1)
        self.assertEqual(ra.exit_code([ok], ["NP-01", "CT-06"]), 1)


class RowSelection(unittest.TestCase):
    def test_unknown_or_empty_rows_are_rejected(self):
        with self.assertRaises(ValueError):
            ra.select_rows("CT-06,CT-99")
        with self.assertRaises(ValueError):
            ra.select_rows(" , ")
        self.assertEqual(run(rows="CT-99")[0], 2)

    def test_prerequisite_is_added_in_run_order(self):
        self.assertEqual(ra.select_rows("CT-06,CT-05-ccd"), ["CT-05-ccd", "NP-01", "CT-06"])


if __name__ == "__main__":
    unittest.main()
