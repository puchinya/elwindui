#!/usr/bin/env python3
"""AppKit runner for tests/e2e/observable-owner-paths-focus.md (Issue #358).

Builds `examples/owner-paths-demo`, drives it through the checked-in `macos-ui-driver` with real
mouse and keyboard input, judges every row by the AX values the case names, and writes immutable
evidence under `.agent-state/issues/<issue>/e2e/<head>/<run-id>/` (one PNG per row, `session.json`,
`results.json`, and a Markdown table in `summary.md`).

Usage (from the repository root):

    python3 tests/e2e/observable-owner-paths-focus/run-appkit.py [--issue 358] [--rows OP-01,OP-02]

Rows are stateful and run in the order of the case, so a requested subset must hold, for each of
the two groups (OP and FR), a leading run of that group's rows; anything else is rejected.

Every requested row ends with exactly one of PASS / FAIL / BLOCKED / NOT RUN, and the exit status is
0 only when every requested row is PASS (1 otherwise, 2 for invalid arguments, 3 when the build or
the driver preconditions fail). A dirty worktree is refused unless `--allow-dirty` is given, so the
tested HEAD and the binary correspond; the runner builds the binary itself and records its hash.

macOS only lets the frontmost application yield activation, so when the demo window cannot be
brought to the front the runner prints a prompt and waits for one click on the window. Do not use
the mouse or keyboard while it runs.

`test_run_appkit.py` next to this file exercises the row judgements and the runner's reporting
against a simulated fixture (no driver, no app): `python3 -m unittest discover -s
tests/e2e/observable-owner-paths-focus`.
"""

from __future__ import annotations

import argparse
import datetime as dt
import hashlib
import json
import os
import platform
import subprocess
import sys
import time
from pathlib import Path
from typing import Callable

ROOT = Path(__file__).resolve().parents[3]
BIN = ROOT / "tools/macos-ui-driver/bin/macos-ui-driver"
APP = ROOT / "target/debug/owner-paths-demo"

OP_ROWS = ["OP-01", "OP-02", "OP-03", "OP-04", "OP-05", "OP-08", "OP-06", "OP-07"]
FR_ROWS = ["FR-01", "FR-02", "FR-02b", "FR-03"]
ROW_ORDER = OP_ROWS + FR_ROWS

PATHS = ["store", "env", "nested", "iflet", "match"]
SECTION2 = "2. Focus requests to collapsed targets"
POPUP_TARGET = "Popup target (secondary-click)"


class Blocked(Exception):
    """The row could not be judged (missing precondition, driver failure, unreachable element)."""


class Failed(Exception):
    """The product visibly misbehaved before the row could finish (the row is FAIL)."""


# --- driver-backed runner ------------------------------------------------------------------------

class Runner:
    """Real input through `macos-ui-driver`. Rows only use the public methods below, so a simulated
    runner with the same surface can stand in for it (`test_run_appkit.py`)."""

    def __init__(self, run_dir: Path, wait_front: float):
        self.run_dir = run_dir
        self.wait_front = wait_front
        self.pid = 0
        self.wid = 0
        self.log = open(run_dir / "driver.log", "w")

    def drv(self, *args: str, check: bool = True) -> dict:
        cmd = [str(BIN), *args]
        proc = subprocess.run(cmd, capture_output=True, text=True)
        self.log.write(f"$ {' '.join(cmd)}\n{proc.stdout.strip()}\n")
        if proc.stderr.strip():
            self.log.write(f"stderr: {proc.stderr.strip()}\n")
        self.log.flush()
        try:
            out = json.loads(proc.stdout) if proc.stdout.strip() else {}
        except json.JSONDecodeError:
            out = {"raw": proc.stdout}
        if check and not out.get("success", False):
            raise Blocked(f"driver {args[0]} failed: {out.get('error', proc.stdout.strip())}")
        return out

    def alive(self) -> bool:
        try:
            os.kill(self.pid, 0)
            return True
        except OSError:
            return False

    def launch(self) -> None:
        out = self.drv("launch", "--path", str(APP), "--wait-window-timeout", "5")
        self.pid = out["pid"]
        self.wid = out["window"]["window_id"]

    def terminate(self) -> None:
        if self.pid and self.alive():
            self.drv("terminate", "--pid", str(self.pid), "--timeout", "5", check=False)

    # AX reads.

    def _nodes(self, wid: int | None) -> list[dict]:
        tree = self.drv("dump-tree", "--pid", str(self.pid), "--window-id", str(wid or self.wid))
        flat: list[dict] = []

        def walk(node: dict) -> None:
            flat.append(node)
            for child in node.get("children", []):
                walk(child)

        walk(tree["root"])
        return flat

    def state(self, wid: int | None = None) -> dict:
        """`status`: status lines by prefix (the first line wins); `statics`: every static text
        with geometry; `fields`: text fields in tree order with geometry and AX focus."""
        status, statics, fields = {}, [], []
        for n in self._nodes(wid):
            value = n.get("value")
            geo = {"x": n["position"]["x"], "y": n["position"]["y"],
                   "w": n["size"]["width"], "h": n["size"]["height"]}
            if n["role"] == "AXStaticText" and isinstance(value, str):
                statics.append({"value": value, **geo})
                if "=" in value:
                    key, _, rest = value.partition("=")
                    status.setdefault(key, rest)
            elif n["role"] == "AXTextField":
                fields.append({"id": n["identifier"], "value": value or "",
                               "focused": bool(n.get("focused")), **geo})
        return {"status": status, "statics": statics, "fields": fields}

    def button(self, description: str) -> str:
        for n in self._nodes(None):
            if n["role"] == "AXButton" and n.get("description") == description:
                return n["identifier"]
        raise Blocked(f"button {description!r} not found")

    def windows(self) -> list[int]:
        out = self.drv("list-windows", "--pid", str(self.pid))
        return [w["window_id"] for w in out.get("windows", [])]

    # Real input; every action is gated on the target window being frontmost.

    def front(self, wid: int | None = None) -> bool:
        out = self.drv("focus-window", "--pid", str(self.pid), "--window-id", str(wid or self.wid),
                       "--timeout", "3", check=False)
        return bool(out.get("success"))

    def ensure_front(self, wid: int | None = None) -> None:
        if self.front(wid):
            return
        print("\n>>> Click once on the 'elwindui Owner Paths Demo' window, then keep hands off. "
              f"Waiting up to {int(self.wait_front)}s ...", flush=True)
        deadline = time.time() + self.wait_front
        while time.time() < deadline:
            time.sleep(1.0)
            if self.front(wid):
                print(">>> Window is frontmost; continuing.", flush=True)
                return
        raise Blocked("the demo window could not be brought to the front")

    def click(self, identifier: str) -> None:
        self.ensure_front()
        self.drv("click", "--pid", str(self.pid), "--window-id", str(self.wid),
                 "--identifier", identifier, "--via", "mouse")
        self.settle()

    def secondary_click_at(self, x: float, y: float) -> None:
        self.ensure_front()
        self.drv("point-click", "--pid", str(self.pid), "--window-id", str(self.wid),
                 "--x", f"{x:.1f}", "--y", f"{y:.1f}", "--button", "right")
        self.settle()

    def ax_press(self, identifier: str) -> None:
        """A model-change stimulus that is not user input (it keeps an open popup open)."""
        self.drv("click", "--pid", str(self.pid), "--window-id", str(self.wid),
                 "--identifier", identifier, "--via", "ax-press")
        self.settle()

    def key(self, name: str, wid: int | None = None) -> None:
        self.ensure_front(wid)
        self.drv("press-key", "--pid", str(self.pid), "--window-id", str(wid or self.wid),
                 "--key", name)
        self.settle()

    def popup_key(self, name: str, popup: int) -> None:
        """Sends a key to an open popup. A popup is never the main/AX-focused window, so it can
        not pass the frontmost gate; the row judges the key by its effect (the popup closing)."""
        self.drv("press-key", "--pid", str(self.pid), "--window-id", str(popup), "--key", name,
                 check=False)
        self.settle()

    def type_into(self, field_id: str, text: str) -> None:
        """Types into the field that already has keyboard focus (no focus change by the driver).
        The driver must confirm that this field is focused; the resulting value is judged by the
        row from the AX state, not from the driver's own comparison."""
        self.ensure_front()
        out = self.drv("type-text", "--pid", str(self.pid), "--window-id", str(self.wid),
                       "--identifier", field_id, "--focus-via", "none", "--text", text,
                       check=False)
        if not out.get("focus_confirmed"):
            raise Blocked(f"typing into {field_id}: focus not confirmed ({out.get('error', '')})")
        self.settle()

    def settle(self) -> None:
        time.sleep(0.15)
        if not self.alive():
            raise Blocked("the demo process exited")

    def capture(self, name: str, wid: int | None = None) -> bool:
        path = self.run_dir / f"{name}.png"
        out = self.drv("capture-window", "--pid", str(self.pid), "--window-id",
                       str(wid or self.wid), "--out", str(path), check=False)
        return bool(out.get("success")) and path.is_file() and path.stat().st_size > 0


# --- state helpers -------------------------------------------------------------------------------

def expect(cond: bool, msg: str, notes: list[str]) -> bool:
    notes.append(("ok: " if cond else "MISMATCH: ") + msg)
    return cond


def section2_y(st: dict) -> float:
    for s in st["statics"]:
        if s["value"] == SECTION2:
            return s["y"]
    raise Blocked("section 2 heading not found")


def overlap(a: dict, b: dict) -> float:
    return max(0.0, min(a["y"] + a["h"], b["y"] + b["h"]) - max(a["y"], b["y"]))


def section1(st: dict) -> tuple[dict, dict]:
    """The five rows of section 1: label value by path (None when the line is absent) and native
    field by path, a field belonging to the row whose status line it overlaps vertically. Raises
    Blocked when a section 1 field matches no row (an unexpected field)."""
    limit = section2_y(st)
    labels: dict = {}
    rows: dict = {}
    for s in st["statics"]:
        key, sep, rest = s["value"].partition("=")
        if sep and key in PATHS and key not in labels:
            labels[key] = rest
            rows[key] = s
    fields: dict = {}
    for f in st["fields"]:
        if f["y"] >= limit:
            continue
        best = max(rows, key=lambda k: overlap(rows[k], f), default=None)
        if best is None or overlap(rows[best], f) <= 0:
            raise Blocked(f"section 1 field {f['id']} matches no status row")
        if best in fields:
            raise Blocked(f"two fields on the {best} row")
        fields[best] = f
    return {k: labels.get(k) for k in PATHS}, fields


def section2_fields(st: dict) -> list[dict]:
    limit = section2_y(st)
    return sorted((f for f in st["fields"] if f["y"] > limit), key=lambda f: f["y"])


def field_a(st: dict) -> dict:
    fields = section2_fields(st)
    if not fields:
        raise Blocked("field A not found")
    return fields[0]


def field_b(st: dict) -> dict | None:
    fields = section2_fields(st)
    return fields[1] if len(fields) > 1 else None


def parse_pairs(text: str | None) -> dict:
    if not text or text == "none":
        raise Blocked(f"report line not published: {text!r}")
    out = {}
    for part in text.split(";"):
        key, sep, value = part.partition(":")
        if not sep:
            raise Blocked(f"malformed report part {part!r}")
        out[key] = value
    return out


def report(r) -> tuple[dict, dict]:
    """Presses `Report` and returns (evaluation counts by path, owner titles)."""
    r.click(r.button("Report"))
    s = r.state()["status"]
    evals = {k: int(v) for k, v in parse_pairs(s.get("evals")).items()}
    return evals, parse_pairs(s.get("owners"))


def delta(after: dict, before: dict) -> dict:
    return {k: after.get(k, 0) - before.get(k, 0) for k in PATHS}


# --- expected model ------------------------------------------------------------------------------

class Model:
    """What the fixture's owners must hold after each action (mirrors `main.rs`)."""

    def __init__(self) -> None:
        self.store = "store-A"
        self.cur, self.sel, self.env = "current-A", "selected-A", "env-A"
        self.pcur = self.psel = self.penv = None  # previous owners; None = none yet
        self.swaps = self.pokes = 0
        self.mounted = True

    def labels(self) -> dict:
        if not self.mounted:
            return {k: None for k in PATHS}
        sel = self.sel if self.sel is not None else "none"
        return {"store": self.store, "env": self.env, "nested": self.cur,
                "iflet": sel, "match": sel}

    def fields(self) -> dict:
        if not self.mounted:
            return {}
        out = {"store": self.store, "env": self.env, "nested": self.cur}
        if self.sel is not None:
            out.update(iflet=self.sel, match=self.sel)
        return out

    def owners(self) -> dict:
        dash = lambda v: "-" if v is None else v  # noqa: E731
        return {"cur": self.cur, "sel": self.sel if self.sel is not None else "none",
                "env": self.env, "pcur": dash(self.pcur), "psel": dash(self.psel),
                "penv": dash(self.penv)}

    def swap(self) -> None:
        self.swaps += 1
        x = chr(ord("A") + self.swaps % 26)
        self.pcur, self.cur = self.cur, f"current-{x}"
        self.psel, self.sel = (self.sel if self.sel is not None else None), f"selected-{x}"
        self.penv, self.env = self.env, f"env-{x}"

    def clear(self) -> None:
        self.psel, self.sel = self.sel, None

    def poke(self) -> None:
        self.pokes += 1
        stale = f"STALE-{self.pokes}"
        self.pcur = stale if self.pcur is not None else None
        self.psel = stale if self.psel is not None else None
        self.penv = stale if self.penv is not None else None

    def rename(self) -> None:
        self.cur += "*"
        self.env += "*"
        if self.sel is not None:
            self.sel += "*"

    def write(self, path: str, value: str) -> None:
        if path == "store":
            self.store = value
        elif path == "env":
            self.env = value
        elif path == "nested":
            self.cur = value
        else:
            self.sel = value


def check_view(r, m: Model, notes: list[str], what: str) -> bool:
    """Every section 1 label and field equals the model; no other field is present."""
    labels, fields = section1(r.state())
    ok = expect(labels == m.labels(), f"{what}: labels={labels}", notes)
    values = {k: f["value"] for k, f in fields.items()}
    ok &= expect(values == m.fields(), f"{what}: fields={values}", notes)
    return ok


def check_owners(owners: dict, m: Model, notes: list[str], what: str) -> bool:
    return expect(owners == m.owners(), f"{what}: owners={owners}", notes)


def edit_field(r, path: str, text: str) -> None:
    """Real input: click the row's field, delete its content, type `text`, press tab."""
    _, fields = section1(r.state())
    if path not in fields:
        raise Blocked(f"no {path} field to edit")
    field = fields[path]
    r.click(field["id"])
    _, fields = section1(r.state())
    if not fields.get(path, {}).get("focused"):
        raise Blocked(f"the {path} field did not take AX focus")
    for _ in range(len(field["value"]) + 2):
        r.key("backspace")
    _, fields = section1(r.state())
    if fields.get(path, {}).get("value") != "":
        raise Failed(f"the {path} field was not emptied by backspace: "
                     f"{fields.get(path, {}).get('value')!r}")
    r.type_into(fields[path]["id"], text)
    r.key("tab")


def focus_a(r) -> dict:
    r.click(field_a(r.state())["id"])
    st = r.state()
    if not field_a(st)["focused"]:
        raise Blocked("field A did not take AX focus")
    return st


def focus_events(st: dict) -> list[tuple[int, str]]:
    out = []
    for item in st["status"].get("focus_log", "").split():
        seq, sep, event = item.partition(":")
        if not sep or not seq.isdigit():
            raise Blocked(f"malformed focus event {item!r}")
        out.append((int(seq), event))
    return out


def last_event_seq(st: dict) -> int:
    events = focus_events(st)
    return events[-1][0] if events else 0


def new_events(st: dict, after_seq: int) -> list[str]:
    return [e for s, e in focus_events(st) if s > after_seq]


def last_request(st: dict) -> tuple[int, str]:
    """(`seq`, `<target> -> <result>`) of the latest focus request."""
    text = st["status"].get("last_request", "")
    seq, _, rest = text.partition(" ")
    if not seq.isdigit():
        raise Blocked(f"malformed last_request {text!r}")
    return int(seq), rest


def require_targets(st: dict) -> None:
    if st["status"].get("targets") != "B:ok,D:ok":
        raise Blocked(f"focus targets not identified: targets={st['status'].get('targets')}")


# --- rows ----------------------------------------------------------------------------------------

def row_op01(r, m, notes):
    ok = check_view(r, m, notes, "initial")
    evals, owners = report(r)
    ok &= check_owners(owners, m, notes, "initial")
    ok &= expect(all(evals[k] >= 1 for k in PATHS), f"every line evaluated: {evals}", notes)
    return ok


def row_op02(r, m, notes):
    ok = True
    for path in PATHS:
        text = f"typed-{path}"
        edit_field(r, path, text)
        m.write(path, text)
        ok &= check_view(r, m, notes, f"after typing into {path}")
        ok &= check_owners(report(r)[1], m, notes, f"after typing into {path}")
    return ok


def row_op03(r, m, notes):
    before, _ = report(r)
    r.click(r.button("Bump store"))
    m.store += "+"
    ok = check_view(r, m, notes, "after bump")
    after, owners = report(r)
    ok &= check_owners(owners, m, notes, "after bump")
    want = {k: (1 if k == "store" else 0) for k in PATHS}
    return expect(delta(after, before) == want, f"evals delta={delta(after, before)}", notes) and ok


def row_op04(r, m, notes):
    before, _ = report(r)
    r.click(r.button("Swap owners"))
    m.swap()
    ok = check_view(r, m, notes, "after swap")
    after, owners = report(r)
    ok &= check_owners(owners, m, notes, "after swap")
    d = delta(after, before)
    ok &= expect(d["store"] == 0 and all(d[k] >= 1 for k in PATHS[1:]),
                 f"swap evals delta={d}", notes)
    # Writes after the swap reach the new owner only (the previous owner keeps its title).
    for path in ["env", "nested", "iflet"]:
        text = f"post-swap-{path}"
        edit_field(r, path, text)
        m.write(path, text)
        ok &= check_view(r, m, notes, f"after writing {path} post-swap")
        ok &= check_owners(report(r)[1], m, notes, f"after writing {path} post-swap")
    return ok


def row_op05(r, m, notes):
    before, _ = report(r)
    r.click(r.button("Poke old owners"))
    m.poke()
    ok = check_view(r, m, notes, "after poke")
    after, owners = report(r)
    ok &= check_owners(owners, m, notes, "after poke (previous owners hold STALE-)")
    ok &= expect(all(v is not None for v in (m.pcur, m.psel, m.penv)),
                 "every previous owner exists, so the poke changed three owners", notes)
    zero = {k: 0 for k in PATHS}
    return expect(delta(after, before) == zero, f"evals delta={delta(after, before)}", notes) and ok


def open_popup(r) -> int:
    target = next((s for s in r.state()["statics"] if s["value"] == POPUP_TARGET), None)
    if target is None:
        raise Blocked("popup target not found")
    before = set(r.windows())
    r.secondary_click_at(target["x"] + 60, target["y"] + target["h"] / 2)
    for _ in range(20):
        new = [w for w in r.windows() if w not in before]
        if new:
            return new[0]
        time.sleep(0.1)
    raise Blocked("context popup did not open")


def close_popup(r, popup: int) -> bool:
    r.popup_key("escape", popup)
    for _ in range(20):
        if popup not in r.windows():
            return True
        time.sleep(0.1)
    return False


def dismiss_strays(r) -> list[int]:
    """Closes windows a row left open (an interrupted OP-08), so they do not block the main
    window's frontmost gate for the following rows. Returns the windows that stayed open."""
    left = []
    for wid in r.windows():
        if wid != r.wid and not close_popup(r, wid):
            left.append(wid)
    return left


def popup_value(r, popup: int) -> str | None:
    return r.state(popup)["status"].get("popup")


def row_op08(r, m, notes):
    tuple_ = lambda: f"{m.store}|{m.env}|{m.cur}"  # noqa: E731
    popup = open_popup(r)
    r.capture("OP-08-open", popup)
    ok = expect(popup_value(r, popup) == tuple_(), f"open: popup={popup_value(r, popup)}", notes)
    store_before = m.store
    r.ax_press(r.button("Bump store"))
    m.store += "+"
    time.sleep(0.2)
    ok &= expect(popup in r.windows(), "popup still open after ax-press", notes)
    ok &= expect(m.store == store_before + "+" and popup_value(r, popup) == tuple_(),
                 f"live: popup={popup_value(r, popup)} want={tuple_()}", notes)
    # Environment and nested owner paths must be live too, not read once at open.
    env_open, cur_open = m.env, m.cur
    r.ax_press(r.button("Rename owners"))
    m.rename()
    time.sleep(0.2)
    ok &= expect(popup in r.windows(), "popup still open after the rename", notes)
    ok &= expect(m.env == env_open + "*" and m.cur == cur_open + "*"
                 and popup_value(r, popup) == tuple_(),
                 f"live rename: popup={popup_value(r, popup)} want={tuple_()}", notes)
    if not close_popup(r, popup):
        raise Failed("escape did not close the popup")
    notes.append("ok: escape closed the popup")
    env_before, cur_before = m.env, m.cur
    r.click(r.button("Swap owners"))
    m.swap()
    ok &= check_view(r, m, notes, "after swap")
    popup = open_popup(r)
    r.capture("OP-08-reopen", popup)
    ok &= expect(popup_value(r, popup) == tuple_() and m.env != env_before
                 and m.cur != cur_before, f"reopen: popup={popup_value(r, popup)}", notes)
    if not close_popup(r, popup):
        raise Failed("escape did not close the reopened popup")
    notes.append("ok: escape closed the reopened popup")
    return ok


def renamed_once(r, m, notes, what: str) -> bool:
    """`Rename owners` changes env/nested/selected once: each of their lines is evaluated exactly
    once (more means a duplicate subscription), the store line not at all."""
    before, _ = report(r)
    r.click(r.button("Rename owners"))
    m.rename()
    ok = check_view(r, m, notes, f"{what}: after rename")
    after, owners = report(r)
    ok &= check_owners(owners, m, notes, f"{what}: after rename")
    want = {k: (0 if k == "store" else 1) for k in PATHS}
    if m.sel is None:
        want.update(iflet=0, match=0)
    return expect(delta(after, before) == want, f"{what}: rename evals delta="
                  f"{delta(after, before)}", notes) and ok


def row_op06(r, m, notes):
    focus_a(r)  # never remove a branch while one of its fields is first responder (#361)
    before, _ = report(r)
    r.click(r.button("Clear selected"))
    m.clear()
    ok = check_view(r, m, notes, "after clear")
    after, owners = report(r)
    ok &= check_owners(owners, m, notes, "after clear")
    d = delta(after, before)
    ok &= expect(d["store"] == d["env"] == d["nested"] == 0, f"clear evals delta={d}", notes)
    # The selected owner the branch just left must no longer drive the view.
    ok &= expect(m.psel is not None, "clear kept the previous selected owner to poke", notes)
    before = after
    r.click(r.button("Poke old owners"))
    m.poke()
    ok &= check_view(r, m, notes, "after poking the cleared selected owner")
    after, owners = report(r)
    ok &= check_owners(owners, m, notes, "after poking the cleared selected owner")
    zero = {k: 0 for k in PATHS}
    ok &= expect(delta(after, before) == zero,
                 f"poke after clear evals delta={delta(after, before)}", notes)
    ok &= renamed_once(r, m, notes, "while cleared")
    focus_a(r)
    r.click(r.button("Swap owners"))
    m.swap()
    ok &= check_view(r, m, notes, "after re-entry")
    ok &= check_owners(report(r)[1], m, notes, "after re-entry")
    for path in ["iflet", "match"]:
        text = f"reentry-{path}"
        edit_field(r, path, text)
        m.write(path, text)
        ok &= check_view(r, m, notes, f"after typing into the restored {path} field")
        ok &= check_owners(report(r)[1], m, notes, f"after typing into the restored {path} field")
    ok &= renamed_once(r, m, notes, "after re-entry")
    return ok


def row_op07(r, m, notes):
    focus_a(r)
    r.click(r.button("Toggle mounted"))
    m.mounted = False
    st = r.state()
    ok = expect(st["status"].get("block") == "unmounted", f"block={st['status'].get('block')}",
                notes)
    ok &= check_view(r, m, notes, "unmounted")
    before, _ = report(r)
    r.click(r.button("Bump store"))
    m.store += "+"
    r.click(r.button("Rename owners"))
    m.rename()
    r.click(r.button("Swap owners"))
    m.swap()
    after, owners = report(r)
    ok &= check_owners(owners, m, notes, "changes while unmounted")
    zero = {k: 0 for k in PATHS}
    ok &= expect(delta(after, before) == zero,
                 f"no evaluation while unmounted: delta={delta(after, before)}", notes)
    focus_a(r)
    r.click(r.button("Toggle mounted"))
    m.mounted = True
    st = r.state()
    ok &= expect("block" not in st["status"], "block line gone after remount", notes)
    ok &= check_view(r, m, notes, "remounted (current values)")
    edit_field(r, "nested", "remounted-nested")
    m.write("nested", "remounted-nested")
    ok &= check_view(r, m, notes, "after typing into a restored field")
    ok &= check_owners(report(r)[1], m, notes, "after typing into a restored field")
    ok &= renamed_once(r, m, notes, "after remount")
    before, _ = report(r)
    r.click(r.button("Bump store"))
    m.store += "+"
    ok &= check_view(r, m, notes, "after remount: after bump")
    after, owners = report(r)
    ok &= check_owners(owners, m, notes, "after remount: after bump")
    want = {k: (1 if k == "store" else 0) for k in PATHS}
    ok &= expect(delta(after, before) == want, f"after remount: bump evals delta="
                 f"{delta(after, before)}", notes)
    return ok


def refused(r, notes, action: Callable[[], None], target: str, focused: str,
            native_a: bool) -> bool:
    """Runs `action`, which must issue exactly one fresh request for `target` that `focus()`
    refuses, leaving `focused`, the AX focus and the focus events unchanged."""
    st = r.state()
    require_targets(st)
    seq0, events0 = last_request(st)[0], last_event_seq(st)
    action()
    st = r.state()
    seq, result = last_request(st)
    ok = expect(seq == seq0 + 1 and result == f"{target} -> false",
                f"fresh request: last_request={seq} {result} (before {seq0})", notes)
    ok &= expect(st["status"].get("focused") == focused, f"focused={st['status'].get('focused')}",
                 notes)
    ok &= expect(new_events(st, events0) == [], f"no focus events: {new_events(st, events0)}",
                 notes)
    a_focused = field_a(st)["focused"]
    ax_focused = [f["id"] for f in st["fields"] if f["focused"]]
    if native_a:
        ok &= expect(a_focused and len(ax_focused) == 1, "A keeps the AX focus", notes)
    else:
        ok &= expect(ax_focused == [], f"no native field has AX focus: {ax_focused}", notes)
    return ok


def row_fr01(r, m, notes):
    st = focus_a(r)
    ok = expect(st["status"].get("focused") == "A", "precondition focused=A", notes)
    ok &= refused(r, notes, lambda: r.key("enter"), "B", "A", native_a=True)
    before = field_a(r.state())["value"]
    r.type_into(field_a(r.state())["id"], "x")
    after = field_a(r.state())["value"]
    return expect(after == before + "x", f"typing reaches A: {before!r} -> {after!r}", notes) and ok


def row_fr02(r, m, notes):
    focus_a(r)
    for i in range(1, 17):
        r.key("tab")
        if r.state()["status"].get("focused") == "C":
            notes.append(f"C reached after {i} tab presses")
            break
    else:
        raise Blocked("tab never reached C")
    ax_focused = [f["id"] for f in r.state()["fields"] if f["focused"]]
    ok = expect(ax_focused == [], f"precondition: no native field focused at C: {ax_focused}",
                notes)
    return refused(r, notes, lambda: r.key("enter"), "D", "C", native_a=False) and ok


def row_fr02b(r, m, notes):
    st = focus_a(r)
    ok = expect(st["status"].get("focused") == "A", "precondition focused=A", notes)
    return refused(r, notes, lambda: r.click(r.button("Request focus for D")), "D", "A",
                   native_a=True) and ok


def accepted(r, notes, action: Callable[[], None], target: str, want_events: set[str]) -> dict:
    st = r.state()
    require_targets(st)
    seq0, events0 = last_request(st)[0], last_event_seq(st)
    action()
    st = r.state()
    seq, result = last_request(st)
    notes.append(f"events: {new_events(st, events0)}")
    st["_ok"] = (
        expect(seq == seq0 + 1 and result == f"{target} -> true",
               f"fresh request: last_request={seq} {result} (before {seq0})", notes)
        & expect(st["status"].get("focused") == target, f"focused={st['status'].get('focused')}",
                 notes)
        & expect(sorted(new_events(st, events0)) == sorted(want_events),
                 f"focus events {sorted(new_events(st, events0))} == {sorted(want_events)}", notes)
    )
    return st


def row_fr03(r, m, notes):
    r.click(r.button("Toggle hidden container"))
    ok = expect(r.state()["status"].get("hidden") == "Visible", "hidden=Visible", notes)
    focus_a(r)
    st = accepted(r, notes, lambda: r.key("enter"), "B", {"-A", "+B"})
    ok &= st["_ok"]
    b = field_b(st)
    ax_focused = [f["id"] for f in st["fields"] if f["focused"]]
    ok &= expect(b is not None and ax_focused == [b["id"]], f"B has the AX focus: {ax_focused}",
                 notes)
    focus_a(r)
    st = accepted(r, notes, lambda: r.click(r.button("Request focus for D")), "D", {"-A", "+D"})
    ok &= st["_ok"]
    ax_focused = [f["id"] for f in st["fields"] if f["focused"]]
    ok &= expect(ax_focused == [], f"no native field has AX focus: {ax_focused}", notes)
    return ok


ROWS = {
    "OP-01": row_op01, "OP-02": row_op02, "OP-03": row_op03, "OP-04": row_op04,
    "OP-05": row_op05, "OP-08": row_op08, "OP-06": row_op06, "OP-07": row_op07,
    "FR-01": row_fr01, "FR-02": row_fr02, "FR-02b": row_fr02b, "FR-03": row_fr03,
}


# --- orchestration -------------------------------------------------------------------------------

def select_rows(spec: str) -> list[str]:
    """Rows to run, or ValueError: names must be known, and each group must be a leading run."""
    names = [n.strip() for n in spec.split(",") if n.strip()]
    if not names:
        raise ValueError("no rows requested")
    unknown = [n for n in names if n not in ROWS]
    if unknown:
        raise ValueError(f"unknown rows: {', '.join(unknown)}")
    for group in (OP_ROWS, FR_ROWS):
        wanted = [n for n in group if n in names]
        if wanted != group[:len(wanted)]:
            missing = [n for n in group[:group.index(wanted[-1])] if n not in names]
            raise ValueError(f"{wanted[-1]} needs the earlier rows {', '.join(missing)}")
    return [n for n in ROW_ORDER if n in names]


def finish_row(r, row: str, status: str, notes: list[str]) -> tuple[str, str]:
    """Cleans up after a row and captures its evidence. A row is PASS only with its image; any
    failure here (process exit, stray window, capture error or exception) makes it not PASS."""

    def demote(reason: str) -> None:
        nonlocal status
        notes.append(f"blocked: {reason}")
        if status == "PASS":
            status = "BLOCKED"

    image = ""
    try:
        if not r.alive():
            demote("the demo process exited before the evidence capture")
            return status, image
        stray = dismiss_strays(r)
        if stray:
            demote(f"windows {stray} stayed open after the row")
        if r.capture(row):
            image = f"{row}.png"
        else:
            demote("evidence capture failed")
    except Exception as err:  # noqa: BLE001 - every failure must end in a terminal status
        demote(f"evidence step failed: {type(err).__name__}: {err}")
        image = ""
    if status == "PASS" and not image:
        demote("no evidence image")
    return status, image


def run_rows(r, rows: list[str], results: list[dict]) -> None:
    """Runs `rows` against a launched runner, appending one terminal result per row to `results`
    as soon as it is decided, so a later failure cannot lose earlier rows."""
    m = Model()
    for index, row in enumerate(rows):
        notes: list[str] = []
        started = time.time()
        try:
            status = "PASS" if ROWS[row](r, m, notes) else "FAIL"
        except Failed as err:
            status = "FAIL"
            notes.append(f"MISMATCH: {err}")
        except Blocked as err:
            status = "BLOCKED"
            notes.append(f"blocked: {err}")
        except Exception as err:  # a runner defect must not hide the other rows
            status = "BLOCKED"
            notes.append(f"error: {type(err).__name__}: {err}")
        status, image = finish_row(r, row, status, notes)
        results.append({"row": row, "status": status, "notes": notes, "image": image,
                        "seconds": round(time.time() - started, 1)})
        print(f"{row:7} {status:8} "
              f"{'; '.join(n for n in notes if not n.startswith('ok: ')) or 'all checks ok'}",
              flush=True)
        try:
            alive = r.alive()
        except Exception:  # noqa: BLE001
            alive = False
        if not alive:
            complete(results, rows, "NOT RUN", "demo process exited")
            return


def complete(results: list[dict], rows: list[str], status: str, reason: str) -> list[dict]:
    """Gives every requested row without a result the terminal `status`."""
    done = {res["row"] for res in results}
    for row in rows:
        if row not in done:
            results.append({"row": row, "status": status, "notes": [reason], "image": "",
                            "seconds": 0})
    return results


def blocked_all(rows: list[str], reason: str) -> list[dict]:
    return [{"row": row, "status": "BLOCKED", "notes": [f"blocked: {reason}"], "image": "",
             "seconds": 0} for row in rows]


def write_evidence(run_dir: Path, session: dict, results: list[dict]) -> None:
    (run_dir / "session.json").write_text(json.dumps(session, indent=2))
    (run_dir / "results.json").write_text(json.dumps(results, indent=2))
    lines = ["| Row | Status | Notes | Image |", "|---|---|---|---|"]
    for res in results:
        lines.append(f"| {res['row']} | {res['status']} | {'<br>'.join(res['notes'])} | "
                     f"{res['image']} |")
    (run_dir / "summary.md").write_text("\n".join(lines) + "\n")


def exit_code(results: list[dict], rows: list[str]) -> int:
    complete = [res["row"] for res in results] == rows
    return 0 if complete and all(res["status"] == "PASS" for res in results) else 1


def sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def git(*args: str) -> str:
    return subprocess.run(["git", *args], cwd=ROOT, capture_output=True, text=True).stdout.strip()


def main(argv: list[str] | None = None,
         make_runner: Callable[[Path, float], Runner] | None = None,
         run_root: Path | None = None) -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--issue", default="358")
    parser.add_argument("--rows", default=",".join(ROW_ORDER))
    parser.add_argument("--wait-front", type=float, default=120.0)
    parser.add_argument("--allow-dirty", action="store_true",
                        help="run on a dirty worktree (recorded; not acceptance evidence)")
    args = parser.parse_args(argv)
    try:
        rows = select_rows(args.rows)
    except ValueError as err:
        print(f"invalid --rows: {err}", file=sys.stderr)
        return 2

    simulated = make_runner is not None
    head = "simulated" if simulated else git("rev-parse", "HEAD")
    dirty = False if simulated else bool(git("status", "--porcelain"))
    if dirty and not args.allow_dirty:
        print("refusing to run on a dirty worktree (the tested HEAD would not match the binary); "
              "commit first or pass --allow-dirty", file=sys.stderr)
        return 2
    run_id = dt.datetime.now(dt.timezone.utc).strftime("%Y%m%dT%H%M%S%fZ")
    base = run_root or ROOT / ".agent-state/issues" / args.issue / "e2e"
    run_dir = base / head[:12] / run_id
    run_dir.mkdir(parents=True)
    session: dict = {"head": head, "dirty": dirty, "rows": rows}

    # Every exit below goes through `finally`, which gives each requested row a terminal status
    # and writes the evidence, whatever failed (build, driver, launch, a row, terminate).
    results: list[dict] = []
    r = None
    setup_failure: str | None = None
    try:
        if not simulated:
            setup_failure = prepare_host(session, run_dir)
        if setup_failure is None:
            r = (make_runner or Runner)(run_dir, args.wait_front)
            if not simulated:
                doctor = r.drv("doctor", check=False)
                session["doctor"] = doctor
                if not (doctor.get("success") and doctor.get("accessibility")
                        and doctor.get("screen_recording")):
                    setup_failure = "driver doctor failed"
        if setup_failure is None:
            try:
                r.launch()
                session.update(pid=r.pid, window_id=r.wid)
                r.ensure_front()
            except Blocked as err:
                print(f"BLOCKED before rows: {err}", file=sys.stderr)
                complete(results, rows, "BLOCKED", f"blocked: before rows: {err}")
            else:
                run_rows(r, rows, results)
    except Exception as err:  # noqa: BLE001
        session["runner_error"] = f"{type(err).__name__}: {err}"
        print(f"BLOCKED: runner error: {session['runner_error']}", file=sys.stderr)
        complete(results, rows, "BLOCKED", f"error: runner error: {session['runner_error']}")
    finally:
        if setup_failure is not None:
            session["setup_failure"] = setup_failure
            print(f"BLOCKED: {setup_failure}", file=sys.stderr)
            complete(results, rows, "BLOCKED", f"blocked: {setup_failure}")
        if r is not None:
            try:
                r.terminate()
            except Exception as err:  # noqa: BLE001
                session["terminate_error"] = f"{type(err).__name__}: {err}"
        complete(results, rows, "BLOCKED", "blocked: no result was recorded for this row")
        write_evidence(run_dir, session, results)
        print(f"\nevidence: {run_dir}")
    return 3 if setup_failure is not None else exit_code(results, rows)


def prepare_host(session: dict, run_dir: Path) -> str | None:
    """Builds the fixture and records provenance; returns why the host is not usable, or None."""
    build = subprocess.run(["cargo", "build", "-p", "owner-paths-demo"], cwd=ROOT,
                           capture_output=True, text=True)
    (run_dir / "build.log").write_text(build.stdout + build.stderr)
    fresh = subprocess.run([str(ROOT / "tools/macos-ui-driver/verify-e2e-binary.sh")],
                           capture_output=True, text=True)
    session.update(origin_master=git("rev-parse", "origin/master"),
                   macos=platform.mac_ver()[0], arch=platform.machine(),
                   build_exit=build.returncode,
                   driver_sha256=sha256(BIN) if BIN.is_file() else None,
                   driver_freshness=fresh.stdout.strip(),
                   app_sha256=sha256(APP) if APP.is_file() else None)
    if build.returncode != 0:
        return "the fixture build failed"
    if fresh.returncode != 0:
        return "the driver binary is missing or not fresh"
    if session["driver_sha256"] is None or session["app_sha256"] is None:
        return "the driver or app binary is missing"
    return None


if __name__ == "__main__":
    sys.exit(main())
