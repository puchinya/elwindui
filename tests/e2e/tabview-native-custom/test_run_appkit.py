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
import os
import subprocess
import tempfile
import zlib
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
_spec = importlib.util.spec_from_file_location("run_appkit", HERE / "run-appkit.py")
ra = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(ra)
ra.SELECT_POLL = 0

GROUP = ("group",)
WINDOW = {"role": "AXWindow", "position": {"x": 200, "y": 200},
          "size": {"width": 640, "height": 480}}
TAB_SIZE = {"width": 240, "height": 32}
CLOSE_SIZE = {"width": 32, "height": 24}
EDITOR_POS, EDITOR_SIZE = {"x": 200, "y": 288}, {"width": 640, "height": 368}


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
        self.closed: list[dict] = []
        # `click_lag`: an add or close is applied only after the next tree read.
        self.pending = None
        self.stale = None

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
        if self.name == "notepad" and "terminate_empty" in self.faults:
            return {}
        if self.name == "notepad" and "terminate_already_exited" in self.faults:
            return {"success": True, "already_exited": True}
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
        out = [WINDOW, {"role": "AXGroup", "identifier": "",
                        "focused": self.focus == GROUP and not unknown}]
        for i, _ in enumerate(self.docs):
            out.append({"role": "AXRadioButton", "subrole": "AXTabButton",
                        "identifier": f"tab{i}", "description": f"Untitled {i + 1}",
                        "value": "1" if i == self.sel else "0",
                        "position": {"x": 204 + 240 * i, "y": 256}, "size": TAB_SIZE})
            if self._f("close_outside_tab"):
                # Same x as the tab, but below it: not this tab's close button.
                out.append({"role": "AXButton", "description": "Close unrelated",
                            "identifier": f"close{i}",
                            "position": {"x": 411 + 240 * i, "y": 600}, "size": CLOSE_SIZE})
            else:
                out.append({"role": "AXButton", "description": f"Close Untitled {i + 1}",
                            "identifier": f"close{i}",
                            "position": {"x": 411 + 240 * i, "y": 260}, "size": CLOSE_SIZE})
        out.append({"role": "AXButton", "description": "New document", "identifier": "b-new"})
        shown = self.docs if "hidden_editor_exposed" in self.faults else [self.docs[self.sel]]
        if self.stale is not None:
            # `staged_editor`: the tabs and selection are already new, the editor subtree is not.
            shown = self.stale
            if "staged_editor_stuck" not in self.faults:
                self.stale = None
        shown = shown + [d for d in self.closed if "closed_editor_exposed" in self.faults]
        if self.closed and "close_hides_all" in self.faults:
            shown = []
        for doc in shown:
            out.append({"role": "AXTextField", "identifier": doc["id"], "value": doc["value"],
                        "focused": self.focus == ("editor", doc["id"]) and not unknown,
                        "position": EDITOR_POS, "size": EDITOR_SIZE})
        if self.pending is not None:
            self.pending, apply = None, self.pending
            apply()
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
        elif identifier.startswith(("close", "b-new")) and self.faults & {
                "staged_editor", "staged_editor_stuck"} and self.stale is None:
            self.stale = [self.docs[self.sel]]
            self.click(identifier)
        elif identifier.startswith("close"):
            if self._f("close_outside_tab"):
                return
            if "click_lag" in self.faults:
                self.pending = lambda: self._close(int(identifier[5:]))
            else:
                self._close(int(identifier[5:]))
        elif identifier == "b-new":
            if "new_doc_noop" in self.faults:
                return
            if "click_lag" in self.faults:
                self.pending = self._new
                return
            self._new()
        else:
            others = [d["id"] for d in self.docs if d["id"] != identifier]
            if "click_hits_hidden" in self.faults and others:
                self.focus = ("editor", others[0])
            else:
                self.focus = ("editor", identifier)

    def _new(self) -> None:
        self.docs.append({"id": str(self.next_id), "value": ""})
        self.next_id += 1
        self._select(len(self.docs) - 1)

    def _close(self, i: int) -> None:
        # notepad's close_tab: the last document is kept; a surviving selected document stays
        # selected by identity; closing the selected one selects the document now at its index.
        if len(self.docs) <= 1 or i >= len(self.docs):
            if "last_doc_closed" in self.faults:
                self.docs = [{"id": str(self.next_id), "value": ""}]
                self.next_id += 1
            return
        self.closed.append(self.docs.pop(i))
        if "close_keeps_index" in self.faults:
            self.sel = min(self.sel, len(self.docs) - 1)
        elif i < self.sel:
            self.sel -= 1
        elif self.sel >= len(self.docs):
            self.sel = len(self.docs) - 1

    def background(self, name: str, area: dict, window: dict) -> bytes:
        self._check()
        if not self.capture(name):
            raise ra.Blocked(f"capture {name}.png failed")
        return b"\x1f\x1f\x1f"

    def ink(self, name: str, area: dict, window: dict, background: bytes) -> tuple[int, int]:
        self._check()
        if not self.capture(name):
            raise ra.Blocked(f"capture {name}.png failed")
        if "paint_overlay" in self.faults:
            return 1000, 1000  # a uniform surface over the whole area, against the reference
        if "paint_blind" in self.faults:
            return 0, 1000
        ink = 500 if self.docs[self.sel]["value"] else 0
        if "paint_leak" in self.faults and any(
                d["value"] for i, d in enumerate(self.docs) if i != self.sel):
            ink += 300
        return ink, 1000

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
        if self._f("focus_unknown") or self._f("key_unreadable"):
            return {"role": "", "identifier": ""}
        if self._f("key_editor_unknown"):
            return {"role": "AXTextField", "identifier": ""}
        if self._f("key_editor_other"):
            return {"role": "AXTextField", "identifier": "999"}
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

    def test_add_and_close_applied_a_moment_after_the_click_are_accepted(self):
        # notepad updates the tabs a moment after the click, as with a header click.
        code, results = run({"click_lag"})
        self.assertEqual({k: status_of(results, k) for k in ("NP-01", "NP-02", "NP-03")},
                         {"NP-01": "PASS", "NP-02": "PASS", "NP-03": "PASS"}, results)
        self.assertEqual(code, 0)

    def test_tabs_updated_before_the_editor_are_waited_for(self):
        # One read with the new tabs and selection but the previous editor, then the final state.
        code, results = run({"staged_editor"})
        self.assertEqual({k: status_of(results, k) for k in ("NP-01", "NP-02", "NP-03")},
                         {"NP-01": "PASS", "NP-02": "PASS", "NP-03": "PASS"}, results)
        self.assertEqual(code, 0)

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

    def test_unreadable_press_key_with_two_agreeing_tree_reads_is_accepted(self):
        code, results = run({"key_unreadable:CT-06"})
        self.assertEqual(status_of(results, "CT-06"), "PASS")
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

    # CT-05-paint, NP-02, NP-03 (#316 G-1)
    def test_hidden_document_painting_over_fails_ct05_paint(self):
        self.assert_not_pass("paint_leak", "CT-05-paint", "FAIL")

    def test_a_measurement_that_sees_no_text_fails_the_positive_control(self):
        results = self.assert_not_pass("paint_blind", "CT-05-paint", "FAIL")
        notes = next(r["notes"] for r in results if r["row"] == "CT-05-paint")
        self.assertTrue(any(n.startswith("MISMATCH: positive control") for n in notes), notes)

    def test_paint_capture_failure_blocks_ct05_paint(self):
        self.assert_not_pass("capture_fail:CT-05-paint-doc2", "CT-05-paint", "BLOCKED")

    def test_wrong_selection_after_closing_fails_np02(self):
        self.assert_not_pass("close_keeps_index", "NP-02", "FAIL")

    def test_closed_document_still_exposed_fails_np02(self):
        self.assert_not_pass("closed_editor_exposed", "NP-02")

    def test_no_editor_exposed_after_a_close_is_a_fail_not_blocked(self):
        results = self.assert_not_pass("close_hides_all", "NP-02", "FAIL")
        notes = next(r["notes"] for r in results if r["row"] == "NP-02")
        self.assertTrue(any(n.startswith("MISMATCH: exposed []") for n in notes), notes)

    def test_a_uniform_overlay_fails_ct05_paint(self):
        self.assert_not_pass("paint_overlay", "CT-05-paint", "FAIL")

    def test_paint_without_the_empty_editor_reference_is_blocked(self):
        self.assert_not_pass("capture_fail:NP-01-empty", "NP-01", "BLOCKED")

    def test_a_close_button_outside_the_tab_is_not_clicked(self):
        # Clicking it would change nothing, which is NP-03's expected outcome.
        results = self.assert_not_pass("close_outside_tab:NP-03", "NP-03", "BLOCKED")
        notes = next(r["notes"] for r in results if r["row"] == "NP-03")
        self.assertTrue(any("0 close buttons" in n for n in notes), notes)

    def test_an_editor_that_never_catches_up_after_new_document_fails(self):
        self.assert_not_pass("staged_editor_stuck", "NP-01", "FAIL")

    def test_closing_the_last_document_fails_np03(self):
        self.assert_not_pass("last_doc_closed", "NP-03", "FAIL")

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

    def test_unidentified_editor_focus_is_not_overridden_by_the_tree(self):
        # press-key reports an editor without an id; the tree reports the group twice.
        self.assert_not_pass("key_editor_unknown:CT-06", "CT-06", "BLOCKED")

    def test_focus_on_another_known_editor_fails_ct06(self):
        self.assert_not_pass("key_editor_other:CT-06", "CT-06", "FAIL")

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
        for fault in ("terminate_fail", "terminate_forced", "terminate_raises", "terminate_empty",
                      "terminate_already_exited"):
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


# --- the real Runner against mocked driver processes ----------------------------------------------

def tiny_png(width: int = 2, height: int = 2) -> bytes:
    def chunk(kind: bytes, body: bytes) -> bytes:
        return (len(body).to_bytes(4, "big") + kind + body
                + zlib.crc32(kind + body).to_bytes(4, "big"))
    header = width.to_bytes(4, "big") + height.to_bytes(4, "big") + bytes([8, 2, 0, 0, 0])
    raw = b"".join(b"\x00" + b"\x10\x20\x30" * width for _ in range(height))
    return (ra.PNG_MAGIC + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(raw))
            + chunk(b"IEND", b""))


def node(role: str, children=None, **extra) -> dict:
    children = children or []
    return dict({"role": role, "identifier": "", "children": children,
                 "child_count": len(children)}, **extra)


class DriverResponses(unittest.TestCase):
    """`Runner` with `subprocess.run` replaced: one queue of (exit, stdout) per driver command."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.run_dir = Path(self.tmp.name)
        self.r = ra.Runner("notepad", self.run_dir, 0.0)
        self.r.pid, self.r.wid = os.getpid(), 1
        self.replies: dict[str, list] = {}
        self.calls: list[list[str]] = []
        self.original_run, self.original_sleep = ra.subprocess.run, ra.time.sleep
        ra.subprocess.run = self.fake_run
        ra.time.sleep = lambda _s: None

    def tearDown(self):
        ra.subprocess.run, ra.time.sleep = self.original_run, self.original_sleep
        self.r.log.close()
        self.tmp.cleanup()

    def reply(self, command: str, *responses) -> None:
        self.replies.setdefault(command, []).extend(responses)

    def fake_run(self, cmd, capture_output=True, text=True):
        command = cmd[1]
        self.calls.append(cmd)
        queue = self.replies.get(command) or []
        code, out = queue.pop(0) if len(queue) > 1 else (queue[0] if queue else (0, ""))
        if callable(out):
            out = out(cmd)
        if not isinstance(out, str):
            out = json.dumps(out)
        return subprocess.CompletedProcess(cmd, code, stdout=out, stderr="")

    # driver contract
    def test_malformed_responses_are_blocked_even_without_check(self):
        for code, out in [(0, ""), (0, "not json"), (0, "[]"), (1, {"success": True}),
                          (0, {"success": False}), (-9, {"success": True}),
                          (0, {"success": "yes"})]:
            with self.subTest(code=code, out=out):
                self.replies.clear()
                self.reply("terminate", (code, out))
                with self.assertRaises(ra.Blocked):
                    self.r.drv("terminate", check=False)

    def test_a_well_formed_failure_is_returned_without_check(self):
        self.reply("terminate", (1, {"success": False, "error": "x"}))
        self.assertEqual(self.r.drv("terminate", check=False)["error"], "x")
        with self.assertRaises(ra.Blocked):
            self.r.drv("terminate")

    def test_front_with_a_malformed_response_is_blocked(self):
        self.reply("focus-window", (0, ""))
        with self.assertRaises(ra.Blocked):
            self.r.ensure_front()

    # type-text
    def front_ok(self):
        self.reply("focus-window", (0, {"success": True}))

    def test_type_text_known_value_mismatch_is_accepted(self):
        self.front_ok()
        self.reply("type-text", (1, {"success": False, "focus_confirmed": True,
                                     "value_matches_expected": False, "before_value": "",
                                     "after_value": ""}))
        self.r.type_text("M1T")

    def test_type_text_empty_partial_or_error_response_is_blocked(self):
        self.assertFalse(ra.typed({}))
        for code, out in [(0, {}), (0, {"success": True}),
                          (1, {"success": False, "error": "could not resolve element"}),
                          (1, {"success": False, "focus_confirmed": True,
                               "value_matches_expected": True, "before_value": "",
                               "after_value": ""})]:
            with self.subTest(out=out):
                self.replies.clear()
                self.front_ok()
                self.reply("type-text", (code, out))
                with self.assertRaises(ra.Blocked):
                    self.r.type_text("M1T")

    # capture
    def capture_writing(self, data: bytes):
        def write(cmd):
            Path(cmd[cmd.index("--out") + 1]).write_bytes(data)
            return {"success": True}
        self.reply("capture-window", (0, write))

    def test_capture_needs_a_decodable_png(self):
        self.capture_writing(tiny_png())
        self.assertTrue(self.r.capture("ok"))
        for name, data in [("magic-only", ra.PNG_MAGIC + b"x" * 80),
                           ("truncated", tiny_png()[:-12]),
                           ("bad-crc", tiny_png()[:-1] + b"\x00")]:
            with self.subTest(name):
                self.replies.clear()
                self.capture_writing(data)
                self.assertFalse(self.r.capture(name))

    def test_capture_failure_response_is_not_an_image(self):
        self.reply("capture-window", (1, {"success": False, "error": "no window"}))
        self.assertFalse(self.r.capture("none"))

    # dump-tree completeness
    def tree(self, root, truncated=False):
        return (0, {"success": True, "truncated": truncated, "root": root})

    def test_complete_tree_is_flattened(self):
        self.reply("dump-tree", self.tree(node("AXWindow", [node("AXGroup", [node("AXButton")])])))
        self.assertEqual([n["role"] for n in self.r.nodes()], ["AXWindow", "AXGroup", "AXButton"])
        self.assertIn("--max-depth", self.calls[0])

    def test_truncated_or_cut_tree_is_blocked(self):
        cut = node("AXWindow", [node("AXGroup")])
        cut["children"][0]["child_count"] = 3  # children cut at the depth limit
        for reply in [self.tree(node("AXWindow"), truncated=True),
                      (0, {"success": True, "root": node("AXWindow")}),
                      self.tree(cut)]:
            with self.subTest(reply=reply):
                self.replies.clear()
                self.reply("dump-tree", reply)
                with self.assertRaises(ra.Blocked):
                    self.r.nodes()

    def test_a_child_list_that_changed_between_reads_is_read_again(self):
        cut = node("AXWindow", [node("AXGroup")])
        cut["child_count"] = 2
        self.reply("dump-tree", self.tree(cut), self.tree(node("AXWindow", [node("AXGroup")])))
        self.assertEqual(len(self.r.nodes()), 2)


class RowSelection(unittest.TestCase):
    def test_unknown_or_empty_rows_are_rejected(self):
        with self.assertRaises(ValueError):
            ra.select_rows("CT-06,CT-99")
        with self.assertRaises(ValueError):
            ra.select_rows(" , ")
        self.assertEqual(run(rows="CT-99")[0], 2)

    def test_prerequisite_is_added_in_run_order(self):
        self.assertEqual(ra.select_rows("CT-06,CT-05-ccd"), ["CT-05-ccd", "NP-01", "CT-06"])

    def test_prerequisites_chain(self):
        self.assertEqual(ra.select_rows("NP-03"), ["NP-01", "NP-02", "NP-03"])
        self.assertEqual(ra.select_rows("CT-05-paint"), ["NP-01", "CT-05-paint"])


def encode_png(width: int, height: int, pixels, filters) -> bytes:
    """An 8-bit RGB PNG of `pixels` (rows of (r, g, b)), row y encoded with filters[y % len]."""
    def chunk(kind: bytes, body: bytes) -> bytes:
        return (len(body).to_bytes(4, "big") + kind + body
                + zlib.crc32(kind + body).to_bytes(4, "big"))

    raw, prev = b"", bytes(width * 3)
    for y, row in enumerate(pixels):
        line = bytes(c for px in row for c in px)
        kind = filters[y % len(filters)]
        out = bytearray()
        for i, value in enumerate(line):
            a = line[i - 3] if i >= 3 else 0
            b = prev[i]
            c = prev[i - 3] if i >= 3 else 0
            if kind == 0:
                pred = 0
            elif kind == 1:
                pred = a
            elif kind == 2:
                pred = b
            elif kind == 3:
                pred = (a + b) >> 1
            else:
                p = a + b - c
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                pred = a if pa <= pb and pa <= pc else (b if pb <= pc else c)
            out.append((value - pred) & 0xFF)
        raw += bytes([kind]) + bytes(out)
        prev = line
    header = width.to_bytes(4, "big") + height.to_bytes(4, "big") + bytes([8, 2, 0, 0, 0])
    return (ra.PNG_MAGIC + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(raw))
            + chunk(b"IEND", b""))


class PaintMeasurement(unittest.TestCase):
    """CT-05-paint's pixel path on real PNG bytes: decoding (every filter type), the AX-to-pixel
    mapping and the ink count."""

    def picture(self, ink_at=()) -> list[list[tuple[int, int, int]]]:
        rows = [[(31, 31, 31)] * 40 for _ in range(30)]
        for x, y in ink_at:
            rows[y][x] = (230, 230, 230)
        return rows

    def decode(self, rows, filters=(0, 1, 2, 3, 4)):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "p.png"
            path.write_bytes(encode_png(40, 30, rows, filters))
            return ra.decode_png(path)

    def test_every_filter_type_decodes_to_the_original_pixels(self):
        rows = [[((x * 7 + y * 3) % 256, (x * 11) % 256, (y * 13) % 256) for x in range(40)]
                for y in range(30)]
        image = self.decode(rows)
        self.assertEqual(image[:3], (40, 30, 3))
        self.assertEqual(image[3], [bytes(c for px in row for c in px) for row in rows])

    def test_ink_counts_only_pixels_away_from_the_background(self):
        image = self.decode(self.picture(ink_at=[(10, 10), (11, 10), (30, 20)]))
        bg = bytes((31, 31, 31))
        self.assertEqual(ra.dominant(image, (0, 0, 40, 30)), bg)
        self.assertEqual(ra.ink_in(image, (0, 0, 40, 30), bg), (3, 1200))
        self.assertEqual(ra.ink_in(image, (20, 0, 40, 30), bg), (1, 600))
        self.assertEqual(ra.ink_in(self.decode(self.picture()), (0, 0, 40, 30), bg), (0, 1200))

    def test_a_uniform_surface_over_the_whole_area_is_ink(self):
        # Another page's opaque surface, one color, covering the empty editor completely: its own
        # most common color would hide it, the known empty-editor background does not.
        overlay = [[(220, 220, 220)] * 40 for _ in range(30)]
        image = self.decode(overlay)
        self.assertEqual(ra.ink_in(image, (0, 0, 40, 30), bytes((31, 31, 31))), (1200, 1200))
        self.assertEqual(ra.ink_in(image, (0, 0, 40, 30), ra.dominant(image, (0, 0, 40, 30))),
                         (0, 1200))

    def test_area_maps_points_to_capture_pixels_without_the_caret_strip(self):
        window = {"position": {"x": 200, "y": 200}, "size": {"width": 640, "height": 480}}
        editor = {"position": {"x": 200, "y": 288}, "size": {"width": 640, "height": 368}}
        x0, y0, x1, y1 = ra.area_pixels(editor, window, 1280, 960)
        inset, strip = ra.INSET * 2, ra.CARET_STRIP * 2
        self.assertEqual((x0, y0, x1, y1), (inset + strip, 176 + inset, 1280 - inset,
                                            176 + 736 - inset))

    def test_missing_or_outside_frames_are_blocked(self):
        window = {"position": {"x": 200, "y": 200}, "size": {"width": 640, "height": 480}}
        with self.assertRaises(ra.Blocked):
            ra.area_pixels({"position": {"x": 200}}, window, 1280, 960)
        with self.assertRaises(ra.Blocked):
            ra.area_pixels({"position": {"x": 900, "y": 288},
                            "size": {"width": 640, "height": 368}}, window, 1280, 960)

    def test_non_rgb_png_is_not_decoded(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "g.png"
            raw = b"".join(b"\x00" + bytes(4) for _ in range(2))
            header = (4).to_bytes(4, "big") + (2).to_bytes(4, "big") + bytes([8, 0, 0, 0, 0])

            def chunk(kind, body):
                return (len(body).to_bytes(4, "big") + kind + body
                        + zlib.crc32(kind + body).to_bytes(4, "big"))
            path.write_bytes(ra.PNG_MAGIC + chunk(b"IHDR", header)
                             + chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b""))
            self.assertTrue(ra.valid_png(path))
            self.assertIsNone(ra.decode_png(path))


if __name__ == "__main__":
    unittest.main()
