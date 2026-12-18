#!/usr/bin/env python3
"""AppKit runner for the CustomTabView rows of tests/e2e/tabview-native-custom.md.

Runs CT-05, CT-06 and NP-01 (and the AX/identity checks #316 G asks for) on
`examples/custom-controls-demo` and `examples/notepad` with real mouse and keyboard input through
the checked-in `macos-ui-driver`, judges each row from AX values, and writes evidence under
`.agent-state/issues/<issue>/e2e/<head>/<run-id>/` (`results.json`, `summary.md`, one PNG per row).

It relies on CustomTabView exposing its tabs (`AXRadioButton`/`AXTabButton`) and the selected
page (Issue #359).

Usage (from the repository root, after `cargo build -p notepad -p custom-controls-demo`):

    python3 tests/e2e/tabview-native-custom/run-appkit.py [--issue 316] [--rows CT-05-ccd,NP-01]

macOS only lets the frontmost application yield activation, so when a demo window cannot be
brought to the front the runner prints a prompt and waits for one click on it. Do not use the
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
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
BIN = ROOT / "tools/macos-ui-driver/bin/macos-ui-driver"
APPS = {
    "ccd": ROOT / "target/debug/custom-controls-demo",
    "notepad": ROOT / "target/debug/notepad",
}
# Row id -> app. Notepad rows share one process and run in this order.
ROW_ORDER = ["CT-05-ccd", "NP-01", "CT-05-np", "G-AX", "CT-06"]
ROW_APP = {"CT-05-ccd": "ccd", "NP-01": "notepad", "CT-05-np": "notepad", "G-AX": "notepad",
           "CT-06": "notepad"}
# Rows that judge the two documents NP-01 creates; they are BLOCKED unless NP-01 passed, and
# requesting one of them runs NP-01 too.
ROW_NEEDS = {"CT-05-np": "NP-01", "G-AX": "NP-01", "CT-06": "NP-01"}
CCD_PAGES = {"Overview": "CustomTabView", "Inspector": "CustomTabViewItem",
             "Activity": "CustomGridSplitter"}


class Blocked(Exception):
    pass


class App:
    def __init__(self, name: str, run_dir: Path, wait_front: float, log):
        self.name = name
        self.run_dir = run_dir
        self.wait_front = wait_front
        self.log = log
        out = self.drv("launch", "--path", str(APPS[name]), "--wait-window-timeout", "5")
        self.pid = out["pid"]
        self.wid = out["window"]["window_id"]

    # --- driver ---------------------------------------------------------------------------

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

    def terminate(self) -> None:
        if self.alive():
            self.drv("terminate", "--pid", str(self.pid), "--timeout", "5", check=False)

    # --- AX reads -------------------------------------------------------------------------

    def nodes(self) -> list[dict]:
        tree = self.drv("dump-tree", "--pid", str(self.pid), "--window-id", str(self.wid))
        flat: list[dict] = []

        def walk(node: dict) -> None:
            flat.append(node)
            for child in node.get("children", []):
                walk(child)

        walk(tree["root"])
        return flat

    def tabs(self) -> list[dict]:
        return [n for n in self.nodes() if n.get("subrole") == "AXTabButton"]

    def selected_tab(self) -> int | None:
        return next((i for i, t in enumerate(self.tabs()) if str(t.get("value")) in ("1", "1.0")),
                    None)

    def editors(self) -> list[dict]:
        return [n for n in self.nodes() if n["role"] in ("AXTextField", "AXTextArea")]

    def texts(self) -> list[str]:
        return [str(n.get("value")) for n in self.nodes()
                if n["role"] == "AXStaticText" and n.get("value")]

    def button(self, description: str) -> str:
        for n in self.nodes():
            if n["role"] == "AXButton" and n.get("description") == description:
                return n["identifier"]
        raise Blocked(f"button {description!r} not found")

    # --- real input -----------------------------------------------------------------------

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
        """Presses a key and returns the element the driver reports as focused afterwards."""
        self.ensure_front()
        args = ["press-key", "--pid", str(self.pid), "--window-id", str(self.wid), "--key", name]
        if modifiers:
            args += ["--modifiers", modifiers]
        out = self.drv(*args)
        self.settle()
        return out.get("focused_element_after") or {}

    def type_text(self, text: str) -> None:
        self.ensure_front()
        # Keys go to the current first responder; the command's own value check targets the
        # group, so its success flag is not meaningful here. A driver error or an unconfirmed
        # window focus still means the keys were not delivered.
        out = self.drv("type-text", "--pid", str(self.pid), "--window-id", str(self.wid),
                       "--role", "AXGroup", "--index", "0", "--focus-via", "none",
                       "--text", text, check=False)
        if out.get("error") or not out.get("focus_confirmed"):
            raise Blocked(f"type-text {text!r} not delivered: {out.get('error', out)}")
        self.settle()

    def select_tab(self, index: int) -> None:
        tabs = self.tabs()
        if index >= len(tabs):
            raise Blocked(f"tab {index} not exposed ({len(tabs)} tabs)")
        self.click(tabs[index]["identifier"])

    def settle(self) -> None:
        time.sleep(0.2)
        if not self.alive():
            raise Blocked(f"{self.name} exited")

    def capture(self, name: str) -> str:
        path = self.run_dir / f"{name}.png"
        self.drv("capture-window", "--pid", str(self.pid), "--window-id", str(self.wid),
                 "--out", str(path), check=False)
        return path.name


def expect(cond: bool, msg: str, notes: list[str]) -> bool:
    notes.append(("ok: " if cond else "MISMATCH: ") + msg)
    return cond


def only_editor(app: App) -> dict:
    editors = app.editors()
    if len(editors) != 1:
        raise Blocked(f"expected exactly one exposed editor, found {len(editors)}")
    return editors[0]


# --- rows -------------------------------------------------------------------------------------

def row_ct05_ccd(app: App, notes: list[str], _ctx: dict) -> bool:
    ok = True
    names = [t.get("description") for t in app.tabs()]
    ok &= expect(names == list(CCD_PAGES), f"tabs={names}", notes)
    for index, (tab, title) in enumerate(CCD_PAGES.items()):
        app.select_tab(index)
        texts = app.texts()
        ok &= expect(app.selected_tab() == index, f"{tab}: selected tab index {app.selected_tab()}",
                     notes)
        ok &= expect(title in texts, f"{tab}: its page title {title!r} is exposed", notes)
        others = [t for name, t in CCD_PAGES.items() if name != tab and t in texts]
        ok &= expect(not others, f"{tab}: other pages hidden (found {others})", notes)
    return ok


def row_np01(app: App, notes: list[str], ctx: dict) -> bool:
    editor = only_editor(app)
    app.click(editor["identifier"])
    app.type_text("DOC1-ORIGINAL")
    ctx["doc1_editor"] = editor["identifier"]
    ok = expect(only_editor(app)["value"] == "DOC1-ORIGINAL",
                f"doc 1 holds {only_editor(app)['value']!r}", notes)
    app.click(app.button("New document"))
    ok &= expect(len(app.tabs()) == 2, f"{len(app.tabs())} tabs after New document", notes)
    ok &= expect(app.selected_tab() == 1, f"selected tab {app.selected_tab()}", notes)
    new_editor = only_editor(app)
    ctx["doc2_editor"] = new_editor["identifier"]
    ok &= expect(new_editor["value"] == "", f"new document is empty ({new_editor['value']!r})",
                 notes)
    app.select_tab(0)
    editor = only_editor(app)
    return ok & expect(editor["value"] == "DOC1-ORIGINAL",
                       f"doc 1 after reselect holds {editor['value']!r}", notes)


def row_ct05_np(app: App, notes: list[str], ctx: dict) -> bool:
    app.select_tab(1)
    editor = only_editor(app)
    app.click(editor["identifier"])
    app.type_text("DOC2-TEXT")
    ok = expect(only_editor(app)["value"] == "DOC2-TEXT",
                f"doc 2 holds {only_editor(app)['value']!r}", notes)
    app.select_tab(0)
    ok &= expect(only_editor(app)["value"] == "DOC1-ORIGINAL",
                 f"doc 1 unchanged: {only_editor(app)['value']!r}", notes)
    app.select_tab(1)
    return ok & expect(only_editor(app)["value"] == "DOC2-TEXT",
                       f"doc 2 unchanged: {only_editor(app)['value']!r}", notes)


def row_g_ax(app: App, notes: list[str], ctx: dict) -> bool:
    """#316 G-1/G-2: only the selected document's editor is exposed, and switching back returns
    the same editor element (kept in place, not recreated)."""
    ok = True
    for index, key in [(0, "doc1_editor"), (1, "doc2_editor"), (0, "doc1_editor")]:
        app.select_tab(index)
        editors = [e["identifier"] for e in app.editors()]
        ok &= expect(editors == [ctx[key]],
                     f"tab {index}: exposed editors {editors} (want only {ctx[key]})", notes)
    return ok


def row_ct06(app: App, notes: list[str], ctx: dict) -> bool:
    app.select_tab(0)
    app.click(only_editor(app)["identifier"])
    app.select_tab(1)
    ok = expect(app.selected_tab() == 1, f"document 2 selected ({app.selected_tab()})", notes)
    # The markers may land nowhere when focus rests on a non-text element, so the row also judges
    # focus directly: after every key press it must never be document 1's (hidden) editor.
    focused = []
    for n in range(1, 4):
        for modifiers, suffix in (("", "T"), ("shift", "S")):
            after = app.key("tab", modifiers=modifiers)
            focused.append(after.get("identifier") or after.get("role", "?"))
            app.type_text(f"M{n}{suffix}")
    ok &= expect(ctx["doc1_editor"] not in focused,
                 f"focus never on doc 1's editor {ctx['doc1_editor']} (focus after each key: "
                 f"{focused})", notes)
    doc2 = only_editor(app)["value"]
    notes.append(f"doc 2 after the markers: {doc2!r}")
    app.select_tab(0)
    doc1 = only_editor(app)
    ok &= expect("M1" not in doc1["value"] and "M2" not in doc1["value"]
                 and "M3" not in doc1["value"], f"no marker in doc 1: {doc1['value']!r}", notes)
    ok &= expect(doc1["value"] == "DOC1-ORIGINAL", "doc 1 still holds its text", notes)
    ok &= expect(doc1["identifier"] == ctx["doc1_editor"], "doc 1 editor kept (same element)",
                 notes)
    app.click(doc1["identifier"])
    app.type_text("OK1")
    value = only_editor(app)["value"]
    # The click places the caret where it lands, so only the insertion itself is checked.
    return ok & expect("OK1" in value and len(value) == len(doc1["value"]) + 3,
                       f"editing works after reselect: {value!r}", notes)


ROWS = {"CT-05-ccd": row_ct05_ccd, "NP-01": row_np01, "CT-05-np": row_ct05_np,
        "G-AX": row_g_ax, "CT-06": row_ct06}


def sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def git(*args: str) -> str:
    return subprocess.run(["git", *args], cwd=ROOT, capture_output=True, text=True).stdout.strip()


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--issue", default="316")
    parser.add_argument("--rows", default=",".join(ROW_ORDER))
    parser.add_argument("--wait-front", type=float, default=120.0)
    args = parser.parse_args()
    requested = {r.strip() for r in args.rows.split(",") if r.strip()}
    unknown = requested - set(ROW_ORDER)
    if unknown or not requested:
        print(f"unknown rows {sorted(unknown)}; choose from {ROW_ORDER}", file=sys.stderr)
        return 2
    requested |= {ROW_NEEDS[r] for r in requested if r in ROW_NEEDS}
    rows = [r for r in ROW_ORDER if r in requested]
    for name in {ROW_APP[r] for r in rows}:
        if not APPS[name].exists():
            print(f"missing {APPS[name]}; build it first", file=sys.stderr)
            return 2

    head = git("rev-parse", "HEAD")
    run_id = dt.datetime.now(dt.timezone.utc).strftime("%Y%m%dT%H%M%SZ")
    run_dir = ROOT / ".agent-state/issues" / args.issue / "e2e" / head[:12] / run_id
    run_dir.mkdir(parents=True)
    log = open(run_dir / "driver.log", "w")
    fresh = subprocess.run([str(ROOT / "tools/macos-ui-driver/verify-e2e-binary.sh")],
                           capture_output=True, text=True)
    doctor = json.loads(subprocess.run([str(BIN), "doctor"], capture_output=True,
                                       text=True).stdout or "{}")
    session = {
        "head": head, "dirty": bool(git("status", "--porcelain")), "macos": platform.mac_ver()[0],
        "arch": platform.machine(), "driver_sha256": sha256(BIN),
        "driver_freshness": fresh.stdout.strip(), "doctor": doctor,
        "apps": {name: sha256(path) for name, path in APPS.items() if path.exists()},
        "rows": rows,
    }
    if fresh.returncode != 0 or not (doctor.get("success") and doctor.get("accessibility")
                                     and doctor.get("screen_recording")):
        (run_dir / "session.json").write_text(json.dumps(session, indent=2))
        print("BLOCKED: driver freshness or doctor failed", file=sys.stderr)
        return 3

    results, apps, ctx = [], {}, {}
    try:
        for row in rows:
            notes: list[str] = []
            name = ROW_APP[row]
            started = time.time()
            app = None
            try:
                need = ROW_NEEDS.get(row)
                if need and not any(r["row"] == need and r["status"] == "PASS" for r in results):
                    raise Blocked(f"needs {need} to PASS first (it sets up the two documents)")
                if name not in apps:
                    apps[name] = App(name, run_dir, args.wait_front, log)
                    time.sleep(0.5)
                    apps[name].ensure_front()
                app = apps[name]
                status = "PASS" if ROWS[row](app, notes, ctx) else "FAIL"
            except Blocked as err:
                status = "BLOCKED"
                notes.append(f"blocked: {err}")
            image = app.capture(row) if app and app.alive() else ""
            results.append({"row": row, "app": name, "status": status, "notes": notes,
                            "image": image, "seconds": round(time.time() - started, 1)})
            print(f"{row:10} {status:7} "
                  f"{'; '.join(n for n in notes if not n.startswith('ok: ')) or 'all checks ok'}",
                  flush=True)
    finally:
        for app in apps.values():
            app.terminate()
        (run_dir / "session.json").write_text(json.dumps(session, indent=2))
        (run_dir / "results.json").write_text(json.dumps(results, indent=2))
        lines = ["| Row | App | Status | Notes | Image |", "|---|---|---|---|---|"]
        for res in results:
            lines.append(f"| {res['row']} | {res['app']} | {res['status']} | "
                         f"{'<br>'.join(res['notes'])} | {res['image']} |")
        (run_dir / "summary.md").write_text("\n".join(lines) + "\n")
        print(f"\nevidence: {run_dir}")
    return 0 if results and all(r["status"] == "PASS" for r in results) else 1


if __name__ == "__main__":
    sys.exit(main())
