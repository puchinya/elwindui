#!/usr/bin/env python3
"""AppKit runner for the CustomTabView rows of tests/e2e/tabview-native-custom.md.

Runs CT-05, CT-06 and NP-01..NP-03 (and the AX and paint parts of #316 G) on
`examples/custom-controls-demo` and `examples/notepad` with real mouse and keyboard input through
the checked-in `macos-ui-driver`, judges each row from AX values (CT-05-paint from pixels), and
writes evidence under `.agent-state/issues/<issue>/e2e/<head>/<run-id>/` (`session.json`,
`results.json`, `summary.md`, `build.log`, `driver.log`, PNGs).

It relies on CustomTabView exposing its tabs (`AXRadioButton`/`AXTabButton`) and the selected
page (Issue #359).

Usage (from the repository root, on a clean worktree; the runner builds both fixtures itself):

    python3 tests/e2e/tabview-native-custom/run-appkit.py [--issue 316] [--rows CT-05-ccd,NP-01]

What a PASS covers, and what it does not:

- `CT-05-ccd` judges the AX exposure only (selected tab, the page's own title, other pages'
  titles absent) and saves one image per selection.
- `CT-05-np` adds real input: a mouse click on the visible editor must focus that editor, and the
  typed text must reach the selected document only.
- `G-AX` judges AX exposure and the Core logical identifier (the editor's accessibility
  identifier), not the NSView.
- `CT-06` observes the focus after the click into document 1, right after switching, and after
  every key; an unknown focus is BLOCKED, and a marker must land in document 2 whenever its editor
  holds the focus.
- `CT-05-paint` measures notepad paint-over in window captures: with empty document 2 selected,
  no pixel of its editor area (less a caret strip) differs in color from the empty editor NP-01
  captured before any other document existed, so a uniform surface over the whole area counts
  too; with document 1 selected, the same area shows its text (positive control). It judges color
  differences in that editor area only.
- `NP-02` and `NP-03` close documents (the G-1 close part): after closing a non-selected and then
  the selected document, the selection follows the case, and only the selected document's editor
  is exposed; the last document is kept.

The conditions in `UNCOVERED` (paint-over on custom-controls-demo pages, clicks on those pages,
the native part of G-2) are never judged here; every run reports them as `NOT RUN`. They do not
change the exit code, which covers the automated rows only.

Exit codes: 0 every requested row PASS (with its image); 1 a row is not PASS; 2 invalid arguments
or dirty worktree; 3 the host is not usable (build, driver freshness, doctor).

Rows that use NP-01's two documents (CT-05-paint, CT-05-np, G-AX, CT-06, NP-02, NP-03) pull NP-01
in and are BLOCKED unless it passed. macOS only lets the frontmost application yield activation, so
when a demo window cannot be brought to the front the runner prints a prompt and waits for one click
on it. Do not use the
mouse or keyboard while it runs.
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
import zlib
from pathlib import Path
from typing import Callable

ROOT = Path(__file__).resolve().parents[3]
BIN = ROOT / "tools/macos-ui-driver/bin/macos-ui-driver"
APPS = {
    "ccd": ROOT / "target/debug/custom-controls-demo",
    "notepad": ROOT / "target/debug/notepad",
}
PACKAGES = {"ccd": "custom-controls-demo", "notepad": "notepad"}
# Automated rows, in run order. Notepad rows share one process.
ROW_ORDER = ["CT-05-ccd", "NP-01", "CT-05-paint", "CT-05-np", "G-AX", "CT-06", "NP-02", "NP-03"]
ROW_APP = {"CT-05-ccd": "ccd", "NP-01": "notepad", "CT-05-paint": "notepad",
           "CT-05-np": "notepad", "G-AX": "notepad", "CT-06": "notepad", "NP-02": "notepad",
           "NP-03": "notepad"}
# Rows that judge the two documents NP-01 creates. NP-02 and NP-03 close documents, so they run
# last; CT-05-paint needs document 2 still empty, so it runs right after NP-01.
ROW_NEEDS = {"CT-05-paint": "NP-01", "CT-05-np": "NP-01", "G-AX": "NP-01", "CT-06": "NP-01",
             "NP-02": "NP-01", "NP-03": "NP-02"}
# Conditions of the case and of #316 G that this runner does not judge. Always reported NOT RUN.
UNCOVERED = {
    "CT-05-ccd-paint": "custom-controls-demo pages have no empty area to measure, so 'nothing "
                       "of a non-selected page paints over the selected one' is judged there "
                       "from the per-selection images (CT-05-ccd-*.png) by eye; notepad is "
                       "measured by CT-05-paint",
    "CT-05-ccd-click": "the custom-controls-demo pages hold no clickable content, so 'a hidden page "
                       "receives no clicks' is only exercised in notepad (CT-05-np)",
    "G-2-native": "NSView identity, setHidden, detach on close, caret and scroll position, and the "
                  "first-responder move before hiding are not observable through AX; G-AX checks "
                  "only the Core logical identifier. They are checked separately, outside this "
                  "runner, by collapsed_page_hides_its_native_editor_in_place in the AppKit "
                  "main-thread regression (cargo run -p elwindui-backend-appkit --features "
                  "native-peer-regression --example native_peer_runtime)",
}
CCD_PAGES = {"Overview": "CustomTabView", "Inspector": "CustomTabViewItem",
             "Activity": "CustomGridSplitter"}
EDITOR_ROLES = ("AXTextField", "AXTextArea")
PNG_MAGIC = b"\x89PNG\r\n\x1a\n"
# CT-05-paint: a pixel is ink when one channel differs from the empty-editor background NP-01
# captured by more than this; the caret strip at the editor's left edge (points) is left out; a
# visible document must show at least INK_MIN ink pixels in the same area (the positive control).
INK_THRESHOLD, CARET_STRIP, INSET, INK_MIN = 48, 8.0, 2.0, 40
# A header click may update the selection a moment later; read it up to this many times.
SELECT_READS, SELECT_POLL = 5, 0.2


class Blocked(Exception):
    """The row could not be judged (missing precondition, driver failure, unknown state)."""


class Failed(Exception):
    """The product visibly misbehaved before the row could finish (the row is FAIL)."""


# --- driver-backed runner ------------------------------------------------------------------------

class Runner:
    """Real input through `macos-ui-driver` for one app. Rows use only the public methods below, so
    a simulated runner with the same surface can stand in for it (`test_run_appkit.py`)."""

    def __init__(self, name: str, run_dir: Path, wait_front: float):
        self.name = name
        self.run_dir = run_dir
        self.wait_front = wait_front
        self.pid = 0
        self.wid = 0
        self.log = open(run_dir / "driver.log", "a")

    def drv(self, *args: str, check: bool = True) -> dict:
        """Runs one driver command. The driver's contract is one JSON object with a boolean
        `success`, exit 0 when it is true and exit 1 when it is false; any other response (empty,
        not JSON, a signal, exit and `success` disagreeing) is BLOCKED whatever `check` says.
        With `check`, `success: false` is BLOCKED too; without it the caller judges the object."""
        cmd = [str(BIN), *args]
        proc = subprocess.run(cmd, capture_output=True, text=True)
        self.log.write(f"$ {' '.join(cmd)}\nexit {proc.returncode}\n{proc.stdout.strip()}\n")
        if proc.stderr.strip():
            self.log.write(f"stderr: {proc.stderr.strip()}\n")
        self.log.flush()
        return driver_response(args[0], proc.returncode, proc.stdout, check)

    def alive(self) -> bool:
        if not self.pid:
            return False
        try:
            os.kill(self.pid, 0)
            return True
        except OSError:
            return False

    def launch(self) -> None:
        out = self.drv("launch", "--path", str(APPS[self.name]), "--wait-window-timeout", "5")
        try:
            self.pid = int(out["pid"])
            self.wid = int(out["window"]["window_id"])
        except (KeyError, TypeError, ValueError) as err:
            raise Blocked(f"launch returned no pid/window: {err}") from err
        time.sleep(0.5)

    def terminate(self) -> dict:
        """Stops the app and returns the driver's verdict ({} when it was never launched)."""
        if not self.pid:
            return {}
        return self.drv("terminate", "--pid", str(self.pid), "--timeout", "5", check=False)

    def nodes(self) -> list[dict]:
        """The window's whole AX tree, flattened. Absence checks rely on it being complete, so a
        truncated tree is BLOCKED (read once more first: a child list can change between the
        driver's two reads of it)."""
        problem = ""
        for _ in range(2):
            tree = self.drv("dump-tree", "--pid", str(self.pid), "--window-id", str(self.wid),
                            "--max-depth", "200")
            flat, problem = flatten_tree(tree)
            if not problem:
                return flat
        raise Blocked(f"dump-tree is incomplete: {problem}")

    def front(self) -> bool:
        out = self.drv("focus-window", "--pid", str(self.pid), "--window-id", str(self.wid),
                       "--timeout", "3", check=False)
        return bool(out.get("success"))

    def ensure_front(self) -> None:
        if self.front():
            return
        print(f"\n>>> Click once on the {self.name} window, then keep hands off. "
              f"Waiting up to {int(self.wait_front)}s ...", flush=True)
        deadline = time.time() + self.wait_front
        while time.time() < deadline:
            time.sleep(1.0)
            if self.front():
                print(">>> Window is frontmost; continuing.", flush=True)
                return
        raise Blocked(f"the {self.name} window could not be brought to the front")

    def click(self, identifier: str) -> None:
        self.ensure_front()
        self.drv("click", "--pid", str(self.pid), "--window-id", str(self.wid),
                 "--identifier", identifier, "--via", "mouse")
        self.settle()

    def key(self, name: str, modifiers: str = "") -> dict:
        """Presses a key; returns the driver's `focused_element_after` (the app's
        AXFocusedUIElement, `role` empty when it could not be read)."""
        self.ensure_front()
        args = ["press-key", "--pid", str(self.pid), "--window-id", str(self.wid), "--key", name]
        if modifiers:
            args += ["--modifiers", modifiers]
        out = self.drv(*args)
        self.settle()
        after = out.get("focused_element_after")
        return after if isinstance(after, dict) else {}

    def type_text(self, text: str) -> None:
        """Posts the keys to whatever holds keyboard focus. With `--focus-via none` the driver
        neither moves nor confirms focus and its value check targets the group, so the rows judge
        focus and delivery from their own AX reads; only a driver error is fatal here."""
        self.ensure_front()
        out = self.drv("type-text", "--pid", str(self.pid), "--window-id", str(self.wid),
                       "--role", "AXGroup", "--index", "0", "--focus-via", "none",
                       "--text", text, check=False)
        if not typed(out):
            raise Blocked(f"type-text {text!r} did not report posting the keys: {out}")
        self.settle()

    def settle(self) -> None:
        time.sleep(0.2)
        if not self.alive():
            raise Blocked(f"{self.name} exited")

    def capture(self, name: str) -> bool:
        path = self.run_dir / f"{name}.png"
        out = self.drv("capture-window", "--pid", str(self.pid), "--window-id", str(self.wid),
                       "--out", str(path), check=False)
        return out["success"] is True and valid_png(path)

    def _area(self, name: str, area: dict, window: dict):
        """Captures the window as `name`.png; the decoded image and `area` (screen points, as the
        AX tree gives them; `window` is the AXWindow node the capture covers) in its pixels.
        BLOCKED when the capture or the mapping fails."""
        if not self.capture(name):
            raise Blocked(f"capture {name}.png failed")
        image = decode_png(self.run_dir / f"{name}.png")
        if image is None:
            raise Blocked(f"{name}.png is not an 8-bit RGB/RGBA PNG")
        return image, area_pixels(area, window, image[0], image[1])

    def background(self, name: str, area: dict, window: dict) -> bytes:
        """The most common color of `area` in a fresh capture: the empty editor's background."""
        return dominant(*self._area(name, area, window))

    def ink(self, name: str, area: dict, window: dict, background: bytes) -> tuple[int, int]:
        """(ink pixels, all pixels) of `area` in a fresh capture, against `background`."""
        image, box = self._area(name, area, window)
        return ink_in(image, box, background)


def driver_response(command: str, returncode: int, stdout: str, check: bool) -> dict:
    try:
        out = json.loads(stdout)
    except json.JSONDecodeError:
        out = None
    if not isinstance(out, dict) or not isinstance(out.get("success"), bool) \
            or returncode != (0 if out["success"] else 1):
        raise Blocked(f"driver {command}: malformed response (exit {returncode}): "
                      f"{stdout.strip()[:200]!r}")
    if check and not out["success"]:
        raise Blocked(f"driver {command} failed: {out.get('error', '')}")
    return out


def typed(out: dict) -> bool:
    """True when a `type-text` response says the keys were posted: success, or the one known
    `success: false` -- its own value check on the target group did not match (the rows judge the
    value themselves). Anything else (an error, missing fields) means the keys may not be posted."""
    fields = ("focus_confirmed", "value_matches_expected", "before_value", "after_value")
    if "error" in out or any(f not in out for f in fields) or out["focus_confirmed"] is not True:
        return False
    return out["success"] is True or out["value_matches_expected"] is False


def flatten_tree(tree: dict) -> tuple[list[dict], str]:
    """Flattens a dump-tree response; the second value says why it is incomplete ('' when not)."""
    if tree.get("truncated") is not False:
        return [], f"truncated={tree.get('truncated')!r}"
    if not isinstance(tree.get("root"), dict):
        return [], "no root"
    flat: list[dict] = []
    stack = [tree["root"]]
    while stack:
        node = stack.pop()
        children = node.get("children", [])
        if not isinstance(children, list) or node.get("child_count") != len(children):
            return [], (f"{node.get('role')} {node.get('identifier')!r} lists {len(children)} of "
                        f"{node.get('child_count')} children")
        flat.append(node)
        stack.extend(reversed(children))
    return flat, ""


def valid_png(path: Path) -> bool:
    """True when `path` decodes as a PNG: signature, every chunk's CRC, a sane IHDR, IDAT data that
    inflates to exactly the size the header implies (non-interlaced), and an IEND."""
    try:
        data = path.read_bytes()
    except OSError:
        return False
    if data[:8] != PNG_MAGIC:
        return False
    pos, header, idat, ended = 8, None, b"", False
    while pos + 12 <= len(data):
        length = int.from_bytes(data[pos:pos + 4], "big")
        kind = data[pos + 4:pos + 8]
        body = data[pos + 8:pos + 8 + length]
        crc = data[pos + 8 + length:pos + 12 + length]
        if len(body) != length or len(crc) != 4 or \
                zlib.crc32(kind + body) != int.from_bytes(crc, "big"):
            return False
        if kind == b"IHDR":
            if length != 13:
                return False
            header = body
        elif kind == b"IDAT":
            idat += body
        elif kind == b"IEND":
            ended = True
            break
        pos += 12 + length
    if not (header and idat and ended):
        return False
    width, height = int.from_bytes(header[0:4], "big"), int.from_bytes(header[4:8], "big")
    depth, color, interlace = header[8], header[9], header[12]
    channels = {0: 1, 2: 3, 3: 1, 4: 2, 6: 4}.get(color)
    if not width or not height or channels is None or depth not in (1, 2, 4, 8, 16):
        return False
    try:
        raw = zlib.decompress(idat)
    except zlib.error:
        return False
    if interlace:
        return len(raw) > 0
    return len(raw) == height * (1 + (width * channels * depth + 7) // 8)


def decode_png(path: Path) -> tuple[int, int, int, list[bytes]] | None:
    """(width, height, channels, rows) of a non-interlaced 8-bit RGB/RGBA PNG, rows unfiltered;
    None for anything else."""
    if not valid_png(path):
        return None
    data = path.read_bytes()
    pos, header, idat = 8, b"", b""
    while pos + 12 <= len(data):
        length = int.from_bytes(data[pos:pos + 4], "big")
        kind, body = data[pos + 4:pos + 8], data[pos + 8:pos + 8 + length]
        if kind == b"IHDR":
            header = body
        elif kind == b"IDAT":
            idat += body
        elif kind == b"IEND":
            break
        pos += 12 + length
    width, height = int.from_bytes(header[0:4], "big"), int.from_bytes(header[4:8], "big")
    depth, color, interlace = header[8], header[9], header[12]
    channels = {2: 3, 6: 4}.get(color)
    if depth != 8 or channels is None or interlace:
        return None
    raw = zlib.decompress(idat)
    stride = width * channels
    rows: list[bytes] = []
    prev = bytearray(stride)
    for y in range(height):
        start = y * (stride + 1)
        kind, line = raw[start], bytearray(raw[start + 1:start + 1 + stride])
        if kind == 1:
            for i in range(channels, stride):
                line[i] = (line[i] + line[i - channels]) & 0xFF
        elif kind == 2:
            for i in range(stride):
                line[i] = (line[i] + prev[i]) & 0xFF
        elif kind == 3:
            for i in range(stride):
                left = line[i - channels] if i >= channels else 0
                line[i] = (line[i] + ((left + prev[i]) >> 1)) & 0xFF
        elif kind == 4:
            for i in range(stride):
                a = line[i - channels] if i >= channels else 0
                b = prev[i]
                c = prev[i - channels] if i >= channels else 0
                p = a + b - c
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                pred = a if pa <= pb and pa <= pc else (b if pb <= pc else c)
                line[i] = (line[i] + pred) & 0xFF
        elif kind != 0:
            return None
        rows.append(bytes(line))
        prev = line
    return width, height, channels, rows


def area_pixels(area: dict, window: dict, width: int, height: int) -> tuple[int, int, int, int]:
    """Maps an AX frame (screen points) into the window capture's pixels, inset by INSET points
    and without the CARET_STRIP at its left edge. BLOCKED when a frame is missing or the result is
    empty or outside the image."""
    try:
        wx, wy = float(window["position"]["x"]), float(window["position"]["y"])
        ww = float(window["size"]["width"])
        ax, ay = float(area["position"]["x"]), float(area["position"]["y"])
        aw, ah = float(area["size"]["width"]), float(area["size"]["height"])
    except (KeyError, TypeError, ValueError):
        raise Blocked("a window or editor frame is missing from the AX tree")
    if ww <= 0:
        raise Blocked("the window has no width")
    scale = width / ww
    x0 = round((ax - wx + INSET + CARET_STRIP) * scale)
    y0 = round((ay - wy + INSET) * scale)
    x1 = round((ax - wx + aw - INSET) * scale)
    y1 = round((ay - wy + ah - INSET) * scale)
    if not (0 <= x0 < x1 <= width and 0 <= y0 < y1 <= height):
        raise Blocked(f"editor area {(x0, y0, x1, y1)} is not inside the {width}x{height} capture")
    return x0, y0, x1, y1


def dominant(image: tuple[int, int, int, list[bytes]], box: tuple[int, int, int, int]) -> bytes:
    """The most common RGB color in `box` (sampled every 4 pixels)."""
    _, _, channels, rows = image
    x0, y0, x1, y1 = box
    counts: dict[bytes, int] = {}
    for y in range(y0, y1, 4):
        row = rows[y]
        for x in range(x0, x1, 4):
            px = row[x * channels:x * channels + 3]
            counts[px] = counts.get(px, 0) + 1
    return max(counts, key=counts.get)


def ink_in(image: tuple[int, int, int, list[bytes]], box: tuple[int, int, int, int],
           background: bytes) -> tuple[int, int]:
    """(ink pixels, all pixels) in `box`: ink differs from `background` -- a known empty editor's
    color, not this image's own -- by more than INK_THRESHOLD in some RGB channel, so a uniform
    surface painted over the whole box counts too."""
    _, _, channels, rows = image
    x0, y0, x1, y1 = box
    ink = 0
    for y in range(y0, y1):
        row = rows[y]
        for x in range(x0, x1):
            i = x * channels
            if (abs(row[i] - background[0]) > INK_THRESHOLD
                    or abs(row[i + 1] - background[1]) > INK_THRESHOLD
                    or abs(row[i + 2] - background[2]) > INK_THRESHOLD):
                ink += 1
    return ink, (x1 - x0) * (y1 - y0)


# --- AX helpers ----------------------------------------------------------------------------------

def expect(cond: bool, msg: str, notes: list[str]) -> bool:
    notes.append(("ok: " if cond else "MISMATCH: ") + msg)
    return bool(cond)


def tabs(nodes: list[dict]) -> list[dict]:
    return [n for n in nodes if n.get("subrole") == "AXTabButton"]


def selected(nodes: list[dict]) -> list[int]:
    return [i for i, t in enumerate(tabs(nodes)) if str(t.get("value")) in ("1", "1.0")]


def editors(nodes: list[dict]) -> list[dict]:
    return [n for n in nodes if n.get("role") in EDITOR_ROLES]


def texts(nodes: list[dict]) -> list[str]:
    return [str(n.get("value")) for n in nodes
            if n.get("role") == "AXStaticText" and n.get("value")]


def button(nodes: list[dict], description: str) -> str:
    for n in nodes:
        if n.get("role") == "AXButton" and n.get("description") == description:
            return n["identifier"]
    raise Blocked(f"button {description!r} not found")


def window_node(nodes: list[dict]) -> dict:
    wins = [n for n in nodes if n.get("role") == "AXWindow"]
    if not wins:
        raise Blocked("no AXWindow in the AX tree")
    return wins[0]


def frame(node: dict) -> tuple[float, float, float, float] | None:
    """(x, y, width, height) of a node, or None when missing, malformed or empty."""
    try:
        x, y = float(node["position"]["x"]), float(node["position"]["y"])
        w, h = float(node["size"]["width"]), float(node["size"]["height"])
    except (KeyError, TypeError, ValueError):
        return None
    return (x, y, w, h) if w > 0 and h > 0 else None


def close_button(nodes: list[dict], index: int) -> str:
    """The close button inside tab `index`'s header: the one `Close` button whose center lies in
    the tab's frame (CustomTabView puts it there). A missing or malformed frame, or no or several
    matches, is BLOCKED -- clicking a button outside the tab would make NP-03's "nothing changes"
    pass without closing anything."""
    ts = tabs(nodes)
    if index >= len(ts):
        raise Blocked(f"tab {index} not exposed ({len(ts)} tabs)")
    tab = frame(ts[index])
    if tab is None:
        raise Blocked(f"tab {index} has no valid frame")
    tx, ty, tw, th = tab
    found = set()
    for n in nodes:
        if n.get("role") != "AXButton" or not str(n.get("description") or "").startswith("Close"):
            continue
        box = frame(n)
        if box is None:
            raise Blocked(f"close button {n.get('identifier')!r} has no valid frame")
        cx, cy = box[0] + box[2] / 2, box[1] + box[3] / 2
        if tx <= cx <= tx + tw and ty <= cy <= ty + th:
            if not n.get("identifier"):
                raise Blocked(f"tab {index}: its close button has no identifier")
            found.add(n["identifier"])
    if len(found) != 1:
        raise Blocked(f"tab {index}: {len(found)} close buttons found ({sorted(found)})")
    return found.pop()


def only_editor(nodes: list[dict]) -> dict:
    eds = editors(nodes)
    if not eds:
        raise Blocked("no editor is exposed")
    if len(eds) > 1:
        raise Failed(f"{len(eds)} editors exposed: {[e.get('identifier') for e in eds]}")
    if not eds[0].get("identifier"):
        raise Blocked("the exposed editor has no identifier")
    return eds[0]


def tree_focus(nodes: list[dict]) -> dict | None:
    """The focused element as the AX tree reports it: an editor wins over its focused ancestors.
    None when no exposed element reports focus."""
    focused = [n for n in nodes if n.get("focused")]
    eds = [n for n in focused if n.get("role") in EDITOR_ROLES]
    if len(eds) > 1:
        raise Failed(f"several editors report focus: {[e.get('identifier') for e in eds]}")
    if eds:
        return eds[0]
    return focused[-1] if focused else None


def classify(node: dict | None, doc1: str, doc2: str) -> str:
    """'doc1', 'doc2', 'editor:<id>' (an editor of neither document), 'other:<role>' or 'unknown'."""
    if not node or not node.get("role"):
        return "unknown"
    if node["role"] in EDITOR_ROLES:
        ident = str(node.get("identifier") or "")
        if ident and ident == doc1:
            return "doc1"
        if ident and ident == doc2:
            return "doc2"
        return f"editor:{ident or '?'}"
    return f"other:{node['role']}"


def select_tab(r, index: int) -> list[dict]:
    """Clicks tab `index`'s header and requires it to be the one selected tab afterwards."""
    ts = tabs(r.nodes())
    if index >= len(ts):
        raise Blocked(f"tab {index} not exposed ({len(ts)} tabs)")
    r.click(ts[index]["identifier"])
    for attempt in range(SELECT_READS):
        if attempt:
            time.sleep(SELECT_POLL)
        nodes = r.nodes()
        sel = selected(nodes)
        if sel == [index]:
            return nodes
    raise Failed(f"clicking tab {index} left the selection at {sel}")


def click_editor(r, editor_id: str, doc1: str, doc2: str) -> list[dict]:
    """Clicks the editor with the mouse; the click must focus that very editor. No exposed focus
    at all is BLOCKED (it may be a hidden editor, but the tree cannot tell)."""
    r.click(editor_id)
    nodes = r.nodes()
    got = tree_focus(nodes)
    if got is None:
        raise Blocked(f"no exposed element reports focus after clicking editor {editor_id}")
    if got.get("identifier") != editor_id:
        raise Failed(f"clicking editor {editor_id} left the focus at "
                     f"{classify(got, doc1, doc2)} ({(got or {}).get('identifier')})")
    return nodes


def type_checked(r, editor_id: str, text: str) -> str:
    """Types into the focused `editor_id` (focus confirmed from the tree first) and returns the
    editor's value afterwards. The caller judges the value."""
    got = tree_focus(r.nodes())
    if not got or got.get("identifier") != editor_id:
        raise Blocked(f"editor {editor_id} is not focused before typing {text!r}")
    r.type_text(text)
    return str(only_editor(r.nodes()).get("value") or "")


def capture_step(r, name: str, notes: list[str]) -> None:
    if not r.capture(name):
        raise Blocked(f"evidence capture {name}.png failed")
    notes.append(f"image: {name}.png")


# --- rows ----------------------------------------------------------------------------------------

def row_ct05_ccd(r, ctx: dict, notes: list[str]) -> bool:
    ok = True
    names = [t.get("description") for t in tabs(r.nodes())]
    ok &= expect(names == list(CCD_PAGES), f"tabs={names}", notes)
    for index, (tab, title) in enumerate(CCD_PAGES.items()):
        shown = texts(select_tab(r, index))
        ok &= expect(title in shown, f"{tab}: its page title {title!r} is exposed", notes)
        others = [t for name, t in CCD_PAGES.items() if name != tab and t in shown]
        ok &= expect(not others, f"{tab}: other pages' titles absent (found {others})", notes)
        capture_step(r, f"CT-05-ccd-{tab}", notes)
    notes.append("scope: AX exposure only; paint-over is CT-05-ccd-paint, clicks CT-05-ccd-click "
                 "(both NOT RUN)")
    return ok


def row_np01(r, ctx: dict, notes: list[str]) -> bool:
    nodes = r.nodes()
    ok = expect(len(tabs(nodes)) == 1 and selected(nodes) == [0],
                f"one document, selected ({len(tabs(nodes))} tabs, selection {selected(nodes)})",
                notes)
    doc1 = only_editor(nodes)
    d1 = doc1["identifier"]
    if doc1.get("value"):
        raise Blocked(f"document 1 does not start empty ({doc1.get('value')!r})")
    # CT-05-paint's reference: the only document, empty and not yet clicked (no caret), so nothing
    # of another page can be over it.
    ctx["empty_editor"] = {"frame": frame(doc1), "background": r.background(
        "NP-01-empty", doc1, window_node(nodes))}
    notes.append(f"image: NP-01-empty.png (empty editor background "
                 f"{tuple(ctx['empty_editor']['background'])})")
    click_editor(r, d1, d1, "")
    value = type_checked(r, d1, "DOC1-ORIGINAL")
    ok &= expect(value == "DOC1-ORIGINAL", f"doc 1 holds {value!r}", notes)
    r.click(button(r.nodes(), "New document"))
    nodes = settle(r, lambda nodes: new_document(nodes, 2, (d1,)))
    ok &= expect(len(tabs(nodes)) == 2, f"{len(tabs(nodes))} tabs after New document", notes)
    ok &= expect(selected(nodes) == [1], f"selection {selected(nodes)}", notes)
    doc2 = only_editor(nodes)
    ok &= expect(doc2["identifier"] != d1, f"doc 2 has its own editor ({doc2['identifier']})",
                 notes)
    ok &= expect(doc2.get("value") == "", f"new document is empty ({doc2.get('value')!r})", notes)
    again = only_editor(select_tab(r, 0))
    ok &= expect(again.get("value") == "DOC1-ORIGINAL",
                 f"doc 1 after reselect holds {again.get('value')!r}", notes)
    ctx.update(doc1=d1, doc2=doc2["identifier"], doc1_text="DOC1-ORIGINAL")
    return ok


def row_ct05_paint(r, ctx: dict, notes: list[str]) -> bool:
    """CT-05 paint-over, measured: with empty document 2 selected, its editor area holds no ink
    (nothing of document 1 paints there); with document 1 selected, the same area shows its text
    (the measurement sees text at all)."""
    d1, d2 = ctx["doc1"], ctx["doc2"]
    nodes = select_tab(r, 1)
    doc2 = only_editor(nodes)
    if doc2["identifier"] != d2:
        raise Failed(f"document 2's editor is {doc2['identifier']}, expected {d2}")
    if doc2.get("value"):
        raise Blocked(f"document 2 is not empty ({doc2.get('value')!r})")
    base = ctx.get("empty_editor") or {}
    if base.get("background") is None or base.get("frame") is None:
        raise Blocked("no empty-editor reference from NP-01")
    if frame(doc2) != base["frame"]:
        raise Blocked(f"document 2's editor frame {frame(doc2)} differs from the empty-editor "
                      f"reference {base['frame']}")
    background = base["background"]
    hidden, total = r.ink("CT-05-paint-doc2", doc2, window_node(nodes), background)
    nodes = select_tab(r, 0)
    doc1 = only_editor(nodes)
    if doc1["identifier"] != d1 or doc1.get("value") != ctx["doc1_text"]:
        raise Blocked(f"document 1 is {doc1['identifier']} holding {doc1.get('value')!r}")
    if doc1.get("position") != doc2.get("position") or doc1.get("size") != doc2.get("size"):
        raise Blocked("the two editors do not share one frame, so one area cannot judge both")
    shown, _ = r.ink("CT-05-paint-doc1", doc1, window_node(nodes), background)
    ok = expect(shown >= INK_MIN, f"positive control: document 1's text shows {shown} ink "
                f"pixels (>= {INK_MIN})", notes)
    ok &= expect(hidden == 0, f"document 2 selected: {hidden} ink pixels of {total} in its "
                 f"editor area against the empty-editor background {tuple(background)} (nothing "
                 "of document 1 paints there)", notes)
    notes.append("image: CT-05-paint-doc2.png, CT-05-paint-doc1.png")
    return ok


def exposed_ids(nodes: list[dict]) -> list[str]:
    return [str(e.get("identifier") or "") for e in editors(nodes)]


def settle(r, done: Callable[[list[dict]], bool] | None) -> list[dict]:
    """The AX tree after an add or close, which notepad applies a moment after the click (as with
    a header click, see `select_tab`). Reads until `done` holds, up to SELECT_READS times, and
    returns the last read; with `done` None every read is taken, for a click that must change
    nothing."""
    nodes: list[dict] = []
    for attempt in range(SELECT_READS):
        if attempt:
            time.sleep(SELECT_POLL)
        nodes = r.nodes()
        if done is not None and done(nodes):
            break
    return nodes


def shows(nodes: list[dict], count: int, sel: int, editor_ok: Callable[[dict], bool]) -> bool:
    """The final state of an add or close: `count` tabs, tab `sel` the only selected one, and
    exactly one exposed editor, for which `editor_ok` holds."""
    eds = editors(nodes)
    return (len(tabs(nodes)) == count and selected(nodes) == [sel] and len(eds) == 1
            and editor_ok(eds[0]))


def new_document(nodes: list[dict], count: int, old: tuple[str, ...]) -> bool:
    """The new document is selected (last) and its own, empty editor is the one exposed."""
    return shows(nodes, count, count - 1, lambda e: str(e.get("identifier") or "") not in
                 ("",) + old and e.get("value") == "")


def close_tab(r, index: int, done: Callable[[list[dict]], bool] | None) -> list[dict]:
    """Clicks tab `index`'s close button and reads until `done` holds (the row's expected final
    state; None: the close must change nothing, so every read is taken)."""
    r.click(close_button(r.nodes(), index))
    return settle(r, done)


def row_np02(r, ctx: dict, notes: list[str]) -> bool:
    """NP-02 with the G-1 exposure checks: three documents, the middle one selected; close the
    first, then the selected one. Only the selected document's editor is ever exposed."""
    d1, d2 = ctx["doc1"], ctx["doc2"]
    nodes = r.nodes()
    if len(tabs(nodes)) != 2:
        raise Blocked(f"NP-02 starts from NP-01's two documents ({len(tabs(nodes))} tabs)")
    r.click(button(nodes, "New document"))
    nodes = settle(r, lambda nodes: new_document(nodes, 3, (d1, d2)))
    ok = expect(len(tabs(nodes)) == 3 and selected(nodes) == [2],
                f"three documents, the new one selected ({len(tabs(nodes))} tabs, "
                f"selection {selected(nodes)})", notes)
    ids = exposed_ids(nodes)
    d3 = ids[0] if len(ids) == 1 else ""
    ok &= expect(d3 not in ("", d1, d2), f"document 3 has its own editor (exposed {ids})", notes)
    nodes = select_tab(r, 1)
    ok &= expect(exposed_ids(nodes) == [d2], f"middle selected: exposed {exposed_ids(nodes)}",
                 notes)
    capture_step(r, "NP-02-three", notes)

    nodes = close_tab(r, 0, lambda nodes: shows(nodes, 2, 0,
                                                lambda e: e.get("identifier") == d2))
    ok &= expect(len(tabs(nodes)) == 2, f"{len(tabs(nodes))} tabs after closing the first", notes)
    ok &= expect(selected(nodes) == [0], f"selection {selected(nodes)} (the same document, now "
                 "first)", notes)
    ok &= expect(exposed_ids(nodes) == [d2], f"exposed {exposed_ids(nodes)} (document 2 only; "
                 f"closed {d1} gone)", notes)
    capture_step(r, "NP-02-closed-first", notes)

    nodes = close_tab(r, 0, lambda nodes: shows(nodes, 1, 0,
                                                lambda e: e.get("identifier") == d3))
    ok &= expect(len(tabs(nodes)) == 1, f"{len(tabs(nodes))} tab after closing the selected one",
                 notes)
    ok &= expect(selected(nodes) == [0], f"selection {selected(nodes)}", notes)
    ok &= expect(exposed_ids(nodes) == [d3], f"exposed {exposed_ids(nodes)} (document 3, now at "
                 "the closed one's index)", notes)
    # From the exposed editors, not `only_editor`: an empty or doubled exposure is already a
    # MISMATCH above and must stay FAIL, not turn BLOCKED.
    values = [e.get("value") for e in editors(nodes)]
    ok &= expect(values == [""], f"document 3 is still empty ({values})", notes)
    ctx["last_doc"] = d3
    return ok


def row_np03(r, ctx: dict, notes: list[str]) -> bool:
    """NP-03: closing the only document keeps it open and selected; the window stays."""
    d3 = ctx["last_doc"]
    nodes = r.nodes()
    if len(tabs(nodes)) != 1:
        raise Blocked(f"NP-03 starts from one document ({len(tabs(nodes))} tabs)")
    nodes = close_tab(r, 0, None)
    ok = expect(len(tabs(nodes)) == 1 and selected(nodes) == [0],
                f"one document, selected ({len(tabs(nodes))} tabs, selection {selected(nodes)})",
                notes)
    ok &= expect(exposed_ids(nodes) == [d3], f"exposed {exposed_ids(nodes)} (the same document)",
                 notes)
    ok &= expect(r.alive(), "the app is still running", notes)
    window_node(nodes)
    notes.append("ok: the window is still exposed")
    return ok


def row_ct05_np(r, ctx: dict, notes: list[str]) -> bool:
    d1, d2 = ctx["doc1"], ctx["doc2"]
    doc2 = only_editor(select_tab(r, 1))
    ok = expect(doc2["identifier"] == d2, f"document 2's editor exposed ({doc2['identifier']})",
                notes)
    before = str(doc2.get("value") or "")
    # Hit test: the mouse click at the visible editor must land on it, not on document 1's.
    click_editor(r, d2, d1, d2)
    notes.append("ok: the click on the visible editor focused document 2's editor")
    value = type_checked(r, d2, "DOC2-TEXT")
    ok &= expect(value == before + "DOC2-TEXT", f"doc 2 holds {value!r}", notes)
    capture_step(r, "CT-05-np-doc2", notes)
    doc1 = only_editor(select_tab(r, 0))
    ok &= expect(doc1["identifier"] == d1 and doc1.get("value") == ctx["doc1_text"],
                 f"doc 1 unchanged: {doc1['identifier']} {doc1.get('value')!r}", notes)
    capture_step(r, "CT-05-np-doc1", notes)
    doc2 = only_editor(select_tab(r, 1))
    ok &= expect(doc2.get("value") == value, f"doc 2 unchanged: {doc2.get('value')!r}", notes)
    ctx["doc2_text"] = value
    notes.append("scope: AX exposure, mouse hit test and typing; paint-over is measured by "
                 "CT-05-paint")
    return ok


def row_g_ax(r, ctx: dict, notes: list[str]) -> bool:
    """#316 G, AX part: only the selected document's editor is exposed, and the editor keeps its
    Core logical identifier across switches. Native (NSView) identity is G-2-native (NOT RUN)."""
    d1, d2 = ctx["doc1"], ctx["doc2"]
    ok = expect(bool(d1) and bool(d2) and d1 != d2, f"editor ids non-empty and distinct "
                f"({d1!r}, {d2!r})", notes)
    for index, want in [(0, d1), (1, d2), (0, d1), (1, d2)]:
        exposed = [e.get("identifier") for e in editors(select_tab(r, index))]
        ok &= expect(exposed == [want], f"tab {index}: exposed editors {exposed} (want [{want}])",
                     notes)
    notes.append("scope: AX exposure and Core logical id; NSView identity, setHidden, caret and "
                 "scroll are G-2-native (NOT RUN)")
    return ok


def check_editor_read(read: str) -> None:
    """An editor focus that is neither document's: unidentifiable is BLOCKED, another known
    editor is FAIL. Neither can be shown not to be document 1's."""
    if read == "editor:?":
        raise Blocked("an editor without an identifier holds the focus")
    if read.startswith("editor:"):
        raise Failed(f"editor {read[7:]} (neither document's) holds the focus")


def observe_focus(r, d1: str, d2: str, key_read: dict | None) -> tuple[str, list[dict], str]:
    """The settled focus after a switch (`key_read` None) or a key press (`key_read` is press-key's
    `focused_element_after`). Returns (where, tree nodes, note).

    - A `doc1` report from any read wins (the row fails on it).
    - An editor of neither document is BLOCKED (no identifier) or FAIL (another editor).
    - Otherwise the result is accepted when press-key and the tree agree; in every other case
      (no key read, an unreadable key read, disagreement) only two tree reads that agree count,
      and a disagreeing key read may only be a non-editor (press-key reads 50 ms after the key,
      before a move into document 2's editor has always settled).
    """
    key = classify(key_read, d1, d2) if key_read is not None else None
    nodes = r.nodes()
    first = classify(tree_focus(nodes), d1, d2)
    reads = [x for x in (key, first) if x is not None]
    if "doc1" in reads:
        return "doc1", nodes, ""
    for read in reads:
        check_editor_read(read)
    if key is not None and key == first and first != "unknown":
        return first, nodes, ""
    nodes = r.nodes()
    second = classify(tree_focus(nodes), d1, d2)
    if second == "doc1":
        return "doc1", nodes, ""
    check_editor_read(second)
    if first == "unknown" or second != first:
        raise Blocked(f"the focus did not settle (key {key}, tree {first} then {second})")
    if key in (None, "unknown"):
        return first, nodes, (f"press-key could not read the focus; two tree reads agree on {first}"
                              if key == "unknown" else "")
    if not key.startswith("other:"):
        raise Blocked(f"the focus reads disagree (key {key}, tree {first} twice)")
    return first, nodes, f"press-key read {key} before the focus settled; two tree reads agree on {first}"


MARKER_KEYS = [("", "T"), ("shift", "S")]


def row_ct06(r, ctx: dict, notes: list[str]) -> bool:
    d1, d2 = ctx["doc1"], ctx["doc2"]
    ok = True
    # Two documents with different, known text, whatever ran before.
    doc1 = only_editor(select_tab(r, 0))
    doc1_text = str(doc1.get("value") or "")
    ok &= expect(doc1["identifier"] == d1 and doc1_text != "",
                 f"doc 1 is {doc1['identifier']} holding {doc1_text!r}", notes)
    doc2 = only_editor(select_tab(r, 1))
    if doc2["identifier"] != d2:
        raise Failed(f"document 2's editor is {doc2['identifier']}, expected {d2}")
    doc2_text = str(doc2.get("value") or "")
    if not doc2_text or doc2_text == doc1_text:
        click_editor(r, d2, d1, d2)
        doc2_text = type_checked(r, d2, "DOC2-CT06")
        if "DOC2-CT06" not in doc2_text:
            raise Blocked(f"could not give document 2 its own text ({doc2_text!r})")
    notes.append(f"doc 1 {doc1_text!r}, doc 2 {doc2_text!r}")

    # Focus document 1's editor, then select document 2 by its header.
    select_tab(r, 0)
    click_editor(r, d1, d1, d2)
    notes.append("ok: after the click, document 1's editor holds the focus")
    select_tab(r, 1)
    where, _, note = observe_focus(r, d1, d2, None)
    ok &= expect(where != "doc1", f"right after the switch the focus is {where}", notes)

    markers: list[str] = []
    for n in range(1, 4):
        for modifiers, suffix in MARKER_KEYS:
            marker = f"M{n}{suffix}"
            markers.append(marker)
            step = f"{'shift+' if modifiers else ''}tab"
            after = r.key("tab", modifiers=modifiers)
            where, nodes, note = observe_focus(r, d1, d2, after)
            if note:
                notes.append(f"note: {step}: {note}")
            ok &= expect(where != "doc1", f"{step} -> focus {where}", notes)
            if selected(nodes) != [1]:
                raise Failed(f"{step}: the selection moved to {selected(nodes)}")
            target = only_editor(nodes)
            if target["identifier"] != d2:
                raise Failed(f"{step}: the exposed editor is {target['identifier']}, not doc 2's")
            before = str(target.get("value") or "")
            r.type_text(marker)
            now = str(only_editor(r.nodes()).get("value") or "")
            if where == "doc2":
                ok &= expect(marker in now and len(now) == len(before) + len(marker),
                             f"{marker} delivered to doc 2 ({now!r})", notes)
            else:
                ok &= expect(now == before,
                             f"{marker} consumed by {where}, doc 2 unchanged ({now!r})", notes)

    # Positive control: typing reaches document 2 once its editor is clicked.
    click_editor(r, d2, d1, d2)
    before = str(only_editor(r.nodes()).get("value") or "")
    now = type_checked(r, d2, "POS")
    ok &= expect("POS" in now and len(now) == len(before) + 3,
                 f"positive control: typing reaches doc 2 ({now!r})", notes)

    doc1 = only_editor(select_tab(r, 0))
    value = str(doc1.get("value") or "")
    leaked = [m for m in markers + ["POS"] if m in value]
    ok &= expect(not leaked, f"no marker in doc 1 (found {leaked}): {value!r}", notes)
    ok &= expect(value == doc1_text, "doc 1 still holds its text", notes)
    ok &= expect(doc1["identifier"] == d1, "doc 1 keeps its Core logical id", notes)
    click_editor(r, d1, d1, d2)
    now = type_checked(r, d1, "OK1")
    # The click places the caret where it lands, so only the insertion itself is checked.
    ok &= expect("OK1" in now and len(now) == len(value) + 3,
                 f"editing works after reselect: {now!r}", notes)
    return ok


ROWS: dict[str, Callable] = {"CT-05-ccd": row_ct05_ccd, "NP-01": row_np01,
                             "CT-05-paint": row_ct05_paint, "CT-05-np": row_ct05_np,
                             "G-AX": row_g_ax, "CT-06": row_ct06, "NP-02": row_np02,
                             "NP-03": row_np03}


# --- orchestration -------------------------------------------------------------------------------

def select_rows(spec: str) -> list[str]:
    """Rows to run, in run order, or ValueError. A row's prerequisite is added."""
    names = {n.strip() for n in spec.split(",") if n.strip()}
    if not names:
        raise ValueError("no rows requested")
    unknown = sorted(names - set(ROW_ORDER))
    if unknown:
        raise ValueError(f"unknown rows {unknown}; choose from {ROW_ORDER}")
    while True:
        needed = {ROW_NEEDS[n] for n in names if n in ROW_NEEDS} - names
        if not needed:
            break
        names |= needed
    return [n for n in ROW_ORDER if n in names]


def result(row: str, status: str, notes: list[str], image: str = "", seconds: float = 0.0) -> dict:
    return {"row": row, "app": ROW_APP.get(row, ""), "status": status, "notes": notes,
            "image": image, "seconds": seconds}


def finish_row(r, row: str, status: str, notes: list[str]) -> tuple[str, str]:
    """Captures the row's image. A row is PASS only with a valid image from a live app."""

    def demote(reason: str) -> None:
        nonlocal status
        notes.append(f"blocked: {reason}")
        if status == "PASS":
            status = "BLOCKED"

    image = ""
    try:
        if not r.alive():
            demote("the app exited before the evidence capture")
        elif r.capture(row):
            image = f"{row}.png"
        else:
            demote("evidence capture failed")
    except Exception as err:  # noqa: BLE001 - every failure must end in a terminal status
        demote(f"evidence step failed: {type(err).__name__}: {err}")
        image = ""
    return status, image


def run_app(r, rows: list[str], results: list[dict], ctx: dict) -> None:
    """Runs one app's rows; appends one terminal result per row as soon as it is decided."""
    for index, row in enumerate(rows):
        notes: list[str] = []
        started = time.time()
        need = ROW_NEEDS.get(row)
        if need and not any(x["row"] == need and x["status"] == "PASS" for x in results):
            results.append(result(row, "BLOCKED", [f"blocked: needs {need} to PASS first"]))
            print(f"{row:10} BLOCKED  needs {need}", flush=True)
            continue
        try:
            status = "PASS" if ROWS[row](r, ctx, notes) else "FAIL"
        except Failed as err:
            status = "FAIL"
            notes.append(f"MISMATCH: {err}")
        except Blocked as err:
            status = "BLOCKED"
            notes.append(f"blocked: {err}")
        except Exception as err:  # noqa: BLE001 - a runner defect must not hide the other rows
            status = "BLOCKED"
            notes.append(f"error: {type(err).__name__}: {err}")
        status, image = finish_row(r, row, status, notes)
        results.append(result(row, status, notes, image, round(time.time() - started, 1)))
        print(f"{row:10} {status:8} "
              f"{'; '.join(n for n in notes if not n.startswith(('ok: ', 'image: '))) or 'ok'}",
              flush=True)
        try:
            alive = r.alive()
        except Exception:  # noqa: BLE001
            alive = False
        if not alive:
            for later in rows[index + 1:]:
                results.append(result(later, "NOT RUN", [f"{r.name} exited"]))
            return


def stop_app(r, rows: list[str], results: list[dict], session: dict) -> None:
    """Terminates a launched app. Only an explicit clean exit counts (`success`, `terminated`,
    `forced: false`); anything else -- an empty or partial response, a forced kill, an app already
    gone, an exception -- makes the app's PASS rows BLOCKED."""
    launched = bool(getattr(r, "pid", 0))
    try:
        out = r.terminate()
        problem = None
        if launched and not (isinstance(out, dict) and out.get("success") is True
                             and out.get("terminated") is True and out.get("forced") is False):
            problem = f"terminate did not confirm a clean exit: {out!r}"
    except Exception as err:  # noqa: BLE001
        out, problem = {}, f"terminate failed: {type(err).__name__}: {err}"
    session.setdefault("terminate", {})[r.name] = {"response": out, "problem": problem}
    if problem:
        for res in results:
            if res["row"] in rows and res["status"] == "PASS":
                res["status"] = "BLOCKED"
                res["notes"].append(f"blocked: cleanup: {problem}")


def complete(results: list[dict], rows: list[str], status: str, reason: str) -> None:
    done = {res["row"] for res in results}
    for row in rows:
        if row not in done:
            results.append(result(row, status, [reason]))


def uncovered() -> list[dict]:
    return [{"row": key, "app": "", "status": "NOT RUN", "notes": [f"not automated: {why}"],
             "image": "", "seconds": 0} for key, why in UNCOVERED.items()]


def write_evidence(run_dir: Path, session: dict, results: list[dict]) -> None:
    (run_dir / "session.json").write_text(json.dumps(session, indent=2))
    (run_dir / "results.json").write_text(json.dumps(results, indent=2))
    lines = ["| Row | App | Status | Notes | Image |", "|---|---|---|---|---|"]
    for res in results:
        lines.append(f"| {res['row']} | {res['app']} | {res['status']} | "
                     f"{'<br>'.join(res['notes'])} | {res['image']} |")
    (run_dir / "summary.md").write_text("\n".join(lines) + "\n")


def exit_code(results: list[dict], rows: list[str]) -> int:
    judged = [res for res in results if res["row"] in rows]
    complete_ = sorted(res["row"] for res in judged) == sorted(rows)
    return 0 if complete_ and all(res["status"] == "PASS" and res["image"]
                                  for res in judged) else 1


def sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def git(*args: str) -> str:
    return subprocess.run(["git", *args], cwd=ROOT, capture_output=True, text=True).stdout.strip()


def prepare_host(session: dict, run_dir: Path, apps: list[str]) -> str | None:
    """Builds the fixtures at this HEAD and records provenance; returns why the host is not usable,
    or None."""
    cmd = ["cargo", "build"] + [arg for a in apps for arg in ("-p", PACKAGES[a])]
    build = subprocess.run(cmd, cwd=ROOT, capture_output=True, text=True)
    (run_dir / "build.log").write_text(f"$ {' '.join(cmd)}\nexit {build.returncode}\n"
                                       + build.stdout + build.stderr)
    fresh = subprocess.run([str(ROOT / "tools/macos-ui-driver/verify-e2e-binary.sh")],
                           capture_output=True, text=True)
    session.update(origin_master=git("rev-parse", "origin/master"), macos=platform.mac_ver()[0],
                   arch=platform.machine(), build_command=" ".join(cmd),
                   build_exit=build.returncode,
                   driver_sha256=sha256(BIN) if BIN.is_file() else None,
                   driver_freshness=fresh.stdout.strip(),
                   app_sha256={a: sha256(APPS[a]) if APPS[a].is_file() else None for a in apps})
    if build.returncode != 0:
        return "the fixture build failed (build.log)"
    if fresh.returncode != 0:
        return "the driver binary is missing or not fresh"
    if session["driver_sha256"] is None or None in session["app_sha256"].values():
        return "the driver or an app binary is missing"
    doctor_proc = subprocess.run([str(BIN), "doctor"], capture_output=True, text=True)
    session["doctor_exit"] = doctor_proc.returncode
    try:
        doctor = driver_response("doctor", doctor_proc.returncode, doctor_proc.stdout, True)
    except Blocked as err:
        session["doctor"] = doctor_proc.stdout
        return f"driver doctor failed: {err}"
    session["doctor"] = doctor
    if not (doctor.get("accessibility") is True and doctor.get("screen_recording") is True):
        return "driver doctor reports missing permissions"
    return None


def main(argv: list[str] | None = None,
         make_runner: Callable[[str, Path, float], Runner] | None = None,
         run_root: Path | None = None) -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--issue", default="316")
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
        print("refusing to run on a dirty worktree (the tested HEAD would not match the binaries); "
              "commit first or pass --allow-dirty", file=sys.stderr)
        return 2
    run_id = dt.datetime.now(dt.timezone.utc).strftime("%Y%m%dT%H%M%S%fZ")
    base = run_root or ROOT / ".agent-state/issues" / args.issue / "e2e"
    run_dir = base / head[:12] / run_id
    run_dir.mkdir(parents=True)
    apps = list(dict.fromkeys(ROW_APP[row] for row in rows))
    session: dict = {"head": head, "dirty": dirty, "rows": rows, "uncovered": list(UNCOVERED)}

    # Every exit below goes through `finally`, which gives each requested row a terminal status
    # and writes the evidence, whatever failed (build, driver, launch, a row, terminate).
    results: list[dict] = []
    setup_failure: str | None = None
    try:
        if not simulated:
            setup_failure = prepare_host(session, run_dir, apps)
        if setup_failure is None:
            ctx: dict = {}
            for app in apps:
                app_rows = [row for row in rows if ROW_APP[row] == app]
                r = (make_runner or Runner)(app, run_dir, args.wait_front)
                try:
                    r.launch()
                    session.setdefault("launch", {})[app] = {"pid": r.pid, "window_id": r.wid}
                    r.ensure_front()
                except Exception as err:  # noqa: BLE001
                    print(f"{app}: BLOCKED before rows: {err}", file=sys.stderr)
                    complete(results, app_rows, "BLOCKED", f"blocked: {app} before rows: {err}")
                else:
                    run_app(r, app_rows, results, ctx)
                finally:
                    stop_app(r, app_rows, results, session)
    except Exception as err:  # noqa: BLE001
        session["runner_error"] = f"{type(err).__name__}: {err}"
        print(f"BLOCKED: runner error: {session['runner_error']}", file=sys.stderr)
        complete(results, rows, "BLOCKED", f"error: runner error: {session['runner_error']}")
    finally:
        if setup_failure is not None:
            session["setup_failure"] = setup_failure
            print(f"BLOCKED: {setup_failure}", file=sys.stderr)
            complete(results, rows, "BLOCKED", f"blocked: {setup_failure}")
        complete(results, rows, "BLOCKED", "blocked: no result was recorded for this row")
        results.sort(key=lambda res: rows.index(res["row"]))
        results += uncovered()
        write_evidence(run_dir, session, results)
        print(f"\nNOT RUN (not automated): {', '.join(UNCOVERED)}")
        print(f"evidence: {run_dir}")
    return 3 if setup_failure is not None else exit_code(results, rows)


if __name__ == "__main__":
    sys.exit(main())
