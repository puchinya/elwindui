#!/usr/bin/env python3
"""AppKit runner for tests/e2e/observable-owner-paths-focus.md (Issue #358).

Drives `examples/owner-paths-demo` through the checked-in `macos-ui-driver` with real mouse and
keyboard input, judges every row by the AX values the case names, and writes immutable evidence
under `.agent-state/issues/<issue>/e2e/<head>/<run-id>/` (one PNG per row, `results.json`, and a
Markdown table in `summary.md`).

Usage (from the repository root, after `cargo build -p owner-paths-demo`):

    python3 tests/e2e/observable-owner-paths-focus/run-appkit.py [--issue 358] [--rows OP-01,FR-01]

macOS only lets the frontmost application yield activation, so when the demo window cannot be
brought to the front the runner prints a prompt and waits for one click on the window. Do not use
the mouse or keyboard while it runs.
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
APP = ROOT / "target/debug/owner-paths-demo"

ROW_ORDER = [
    "OP-01", "OP-02", "OP-03", "OP-04", "OP-05", "OP-08", "OP-06", "OP-07",
    "FR-01", "FR-02", "FR-02b", "FR-03",
]
# Rows whose failure is already tracked (row -> Issue); they still report FAIL, with the Issue next
# to it. Empty since #360 (OP-06/OP-07) was fixed.
KNOWN: dict = {}


class Blocked(Exception):
    pass


class Runner:
    def __init__(self, run_dir: Path, wait_front: float):
        self.run_dir = run_dir
        self.wait_front = wait_front
        self.pid = 0
        self.wid = 0
        self.log = open(run_dir / "driver.log", "w")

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

    def launch(self) -> None:
        out = self.drv("launch", "--path", str(APP), "--wait-window-timeout", "5")
        self.pid = out["pid"]
        self.wid = out["window"]["window_id"]

    def terminate(self) -> None:
        if self.pid and self.alive():
            self.drv("terminate", "--pid", str(self.pid), "--timeout", "5", check=False)

    # --- AX reads -------------------------------------------------------------------------

    def nodes(self, wid: int | None = None) -> list[dict]:
        tree = self.drv("dump-tree", "--pid", str(self.pid), "--window-id", str(wid or self.wid))
        flat: list[dict] = []

        def walk(node: dict) -> None:
            flat.append(node)
            for child in node.get("children", []):
                walk(child)

        walk(tree["root"])
        return flat

    def state(self, wid: int | None = None) -> dict:
        """Status lines by prefix, text fields in order, and which field has AX focus."""
        status, fields = {}, []
        for n in self.nodes(wid):
            value = n.get("value")
            if n["role"] == "AXStaticText" and isinstance(value, str) and "=" in value:
                key, _, rest = value.partition("=")
                status.setdefault(key, rest)
            elif n["role"] == "AXTextField":
                fields.append({"id": n["identifier"], "value": value or "",
                               "focused": bool(n.get("focused")), "node": n})
        focused = next((i for i, f in enumerate(fields) if f["focused"]), None)
        return {"status": status, "fields": fields, "focused_field": focused}

    def button(self, description: str) -> str:
        for n in self.nodes():
            if n["role"] == "AXButton" and n.get("description") == description:
                return n["identifier"]
        raise Blocked(f"button {description!r} not found")

    def static_text(self, value: str) -> dict:
        for n in self.nodes():
            if n["role"] == "AXStaticText" and n.get("value") == value:
                return n
        raise Blocked(f"text {value!r} not found")

    def windows(self) -> list[int]:
        out = self.drv("list-windows", "--pid", str(self.pid))
        return [w["window_id"] for w in out.get("windows", [])]

    # --- real input -----------------------------------------------------------------------

    def front(self, wid: int | None = None) -> bool:
        out = self.drv("focus-window", "--pid", str(self.pid), "--window-id", str(wid or self.wid),
                       "--timeout", "3", check=False)
        return bool(out.get("success"))

    def ensure_front(self) -> None:
        if self.front():
            return
        print("\n>>> Click once on the 'elwindui Owner Paths Demo' window, then keep hands off. "
              f"Waiting up to {int(self.wait_front)}s ...", flush=True)
        deadline = time.time() + self.wait_front
        while time.time() < deadline:
            time.sleep(1.0)
            if self.front():
                print(">>> Window is frontmost; continuing.", flush=True)
                return
        raise Blocked("the demo window could not be brought to the front")

    def click(self, identifier: str, button: str = "left") -> None:
        self.ensure_front()
        self.drv("click", "--pid", str(self.pid), "--window-id", str(self.wid),
                 "--identifier", identifier, "--via", "mouse", "--button", button)
        self.settle()

    def point_click(self, x: float, y: float, button: str = "left") -> None:
        self.ensure_front()
        self.drv("point-click", "--pid", str(self.pid), "--window-id", str(self.wid),
                 "--x", f"{x:.1f}", "--y", f"{y:.1f}", "--button", button)
        self.settle()

    def key(self, name: str, wid: int | None = None, front: bool = True) -> None:
        if front:
            self.ensure_front()
        self.drv("press-key", "--pid", str(self.pid), "--window-id", str(wid or self.wid),
                 "--key", name, check=False)
        self.settle()

    def type_text(self, text: str) -> None:
        self.ensure_front()
        # Keys go to the current first responder; the command's own value check targets the
        # group, so its success flag is not meaningful here.
        self.drv("type-text", "--pid", str(self.pid), "--window-id", str(self.wid),
                 "--role", "AXGroup", "--index", "0", "--focus-via", "none", "--text", text,
                 check=False)
        self.settle()

    def settle(self) -> None:
        time.sleep(0.15)
        if not self.alive():
            raise Blocked("the demo process exited")

    def capture(self, name: str, wid: int | None = None) -> str:
        path = self.run_dir / f"{name}.png"
        self.drv("capture-window", "--pid", str(self.pid), "--window-id", str(wid or self.wid),
                 "--out", str(path), check=False)
        return path.name


# --- rows -------------------------------------------------------------------------------------

def field_by_value(r: Runner, value: str) -> dict:
    for f in r.state()["fields"]:
        if f["value"] == value:
            return f
    raise Blocked(f"text field holding {value!r} not found")


def field_a(r: Runner) -> dict:
    """A is the first field of section 2: the first field below the section 2 heading (section 1
    lines, including the popup target, can vanish after a branch re-entry, #360)."""
    target_y = r.static_text("2. Focus requests to collapsed targets")["position"]["y"]
    for f in r.state()["fields"]:
        if f["node"]["position"]["y"] > target_y:
            return f
    raise Blocked("field A not found")


def focus_a(r: Runner) -> None:
    r.click(field_a(r)["id"])
    if not field_a(r)["focused"]:
        raise Blocked("field A did not take AX focus")


def replace_text(r: Runner, field: dict, text: str) -> None:
    r.click(field["id"])
    for _ in range(len(field["value"]) + 2):
        r.key("backspace", front=False)
    r.type_text(text)
    r.key("tab", front=False)


def expect(cond: bool, msg: str, notes: list[str]) -> bool:
    notes.append(("ok: " if cond else "MISMATCH: ") + msg)
    return cond


def row_op01(r, notes):
    s = r.state()["status"]
    want = {"store": "store-A", "env": "env-A", "nested": "current-A",
            "iflet": "selected-A", "match": "selected-A"}
    values = [f["value"] for f in r.state()["fields"][:5]]
    ok = all(expect(s.get(k) == v, f"{k}={s.get(k)}", notes) for k, v in want.items())
    return expect(values == ["store-A", "env-A", "current-A", "selected-A", "selected-A"],
                  f"fields={values}", notes) and ok


def row_op02(r, notes):
    ok = True
    for key, value in [("store", "store-A"), ("env", "env-A"), ("nested", "current-A"),
                       ("iflet", "selected-A")]:
        replace_text(r, field_by_value(r, value), f"typed-{key}")
        s = r.state()["status"]
        ok &= expect(s.get(key) == f"typed-{key}", f"{key}={s.get(key)}", notes)
    s = r.state()["status"]
    ok &= expect(s.get("match") == "typed-iflet", f"match mirrors iflet: {s.get('match')}", notes)
    return ok


def row_op03(r, notes):
    before = r.state()["status"]["store"]
    r.click(r.button("Bump store"))
    st = r.state()
    return (expect(st["status"]["store"] == before + "+", f"store={st['status']['store']}", notes)
            & expect(st["fields"][0]["value"] == before + "+", f"field={st['fields'][0]['value']}", notes))


def row_op04(r, notes):
    store = r.state()["status"]["store"]
    r.click(r.button("Swap owners"))
    s = r.state()["status"]
    ok = expect(s.get("store") == store, f"store unchanged {s.get('store')}", notes)
    for k, v in [("env", "env-B"), ("nested", "current-B"), ("iflet", "selected-B"),
                 ("match", "selected-B")]:
        ok &= expect(s.get(k) == v, f"{k}={s.get(k)}", notes)
    return ok


def row_op05(r, notes):
    r.click(r.button("Poke old owners"))
    st = r.state()
    texts = list(st["status"].values()) + [f["value"] for f in st["fields"]]
    return expect(not any("STALE-" in t for t in texts), "no STALE- anywhere", notes)


def open_popup(r: Runner) -> int:
    target = r.static_text("Popup target (secondary-click)")
    before = set(r.windows())
    r.point_click(target["position"]["x"] + 60,
                  target["position"]["y"] + target["size"]["height"] / 2, button="right")
    for _ in range(20):
        new = [w for w in r.windows() if w not in before]
        if new:
            return new[0]
        time.sleep(0.1)
    raise Blocked("context popup did not open")


def close_popup(r: Runner, popup: int) -> bool:
    r.front(popup)
    r.key("escape", wid=popup, front=False)
    time.sleep(0.2)
    return popup not in r.windows()


def popup_value(r: Runner, popup: int) -> str:
    return r.state(popup)["status"].get("popup", "")


def row_op08(r, notes):
    s = r.state()["status"]
    want = f"{s['store']}|{s['env']}|{s['nested']}"
    popup = open_popup(r)
    r.capture("OP-08-open", popup)
    ok = expect(popup_value(r, popup) == want, f"open: popup={popup_value(r, popup)}", notes)
    # A real click outside the popup light-dismisses it; the model change is what is under test.
    r.drv("click", "--pid", str(r.pid), "--window-id", str(r.wid),
          "--identifier", r.button("Bump store"), "--via", "ax-press")
    time.sleep(0.2)
    store = r.state()["status"]["store"]
    ok &= expect(popup in r.windows(), "popup still open after ax-press", notes)
    ok &= expect(popup_value(r, popup).startswith(store + "|"),
                 f"live: popup={popup_value(r, popup)} store={store}", notes)
    ok &= expect(close_popup(r, popup), "escape closed the popup", notes)
    r.click(r.button("Swap owners"))
    s = r.state()["status"]
    popup = open_popup(r)
    r.capture("OP-08-reopen", popup)
    want = f"{s['store']}|{s['env']}|{s['nested']}"
    ok &= expect(popup_value(r, popup) == want, f"reopen: popup={popup_value(r, popup)}", notes)
    close_popup(r, popup)
    return ok


def row_op06(r, notes):
    focus_a(r)  # #361: never remove a branch while one of its fields is first responder
    r.click(r.button("Clear selected"))
    s = r.state()["status"]
    ok = expect(s.get("iflet") == "none" and s.get("match") == "none",
                f"after clear iflet={s.get('iflet')} match={s.get('match')}", notes)
    focus_a(r)
    r.click(r.button("Swap owners"))
    st = r.state()
    s = st["status"]
    ok &= expect(s.get("iflet", "").startswith("selected-") and s.get("match", "").startswith("selected-"),
                 f"after swap iflet={s.get('iflet')} match={s.get('match')}", notes)
    ok &= expect(len(st["fields"]) == 6, f"{len(st['fields'])} text fields (want 6)", notes)
    return ok


def row_op07(r, notes):
    focus_a(r)
    r.click(r.button("Toggle mounted"))
    st = r.state()
    ok = expect(st["status"].get("block") == "unmounted", f"block={st['status'].get('block')}", notes)
    ok &= expect(len(st["fields"]) == 1, f"{len(st['fields'])} text fields while unmounted", notes)
    focus_a(r)
    r.click(r.button("Toggle mounted"))
    st = r.state()
    ok &= expect("block" not in st["status"] and len(st["fields"]) == 6,
                 f"remounted: {len(st['fields'])} fields, keys={sorted(st['status'])}", notes)
    return ok


def fr_status(r):
    s = r.state()
    return s["status"].get("focused"), s["status"].get("last_request"), s


def a_has_ax_focus(r) -> bool:
    return field_a(r)["focused"]


def row_fr01(r, notes):
    focus_a(r)
    r.key("enter")
    focused, last, _ = fr_status(r)
    ok = expect(last == "B -> false", f"last_request={last}", notes)
    ok &= expect(focused == "A", f"focused={focused}", notes)
    ok &= expect(a_has_ax_focus(r), "A keeps AX focus", notes)
    r.type_text("x")
    return expect(field_a(r)["value"].endswith("x"), f"A value={field_a(r)['value']!r}", notes) and ok


def row_fr02(r, notes):
    focus_a(r)
    for i in range(1, 17):
        r.key("tab")
        if fr_status(r)[0] == "C":
            notes.append(f"C reached after {i} tab presses")
            break
    else:
        raise Blocked("tab never reached C")
    r.key("enter")
    focused, last, _ = fr_status(r)
    return (expect(last == "D -> false", f"last_request={last}", notes)
            & expect(focused == "C", f"focused={focused}", notes))


def row_fr02b(r, notes):
    focus_a(r)
    r.click(r.button("Request focus for D"))
    focused, last, _ = fr_status(r)
    return (expect(last == "D -> false", f"last_request={last}", notes)
            & expect(focused == "A", f"focused={focused}", notes)
            & expect(a_has_ax_focus(r), "A keeps AX focus", notes))


def row_fr03(r, notes):
    r.click(r.button("Toggle hidden container"))
    ok = expect(r.state()["status"].get("hidden") == "Visible", "hidden=Visible", notes)
    focus_a(r)
    r.key("enter")
    focused, last, st = fr_status(r)
    ok &= expect(last == "B -> true", f"enter: last_request={last}", notes)
    ok &= expect(focused == "B", f"enter: focused={focused}", notes)
    ok &= expect(st["focused_field"] is not None and st["fields"][st["focused_field"]]["value"] == ""
                 and not a_has_ax_focus(r), "B has AX focus", notes)
    focus_a(r)
    r.click(r.button("Request focus for D"))
    focused, last, st = fr_status(r)
    ok &= expect(last == "D -> true", f"button: last_request={last}", notes)
    ok &= expect(focused == "D", f"button: focused={focused} focus_log={st['status'].get('focus_log')}", notes)
    ok &= expect(st["focused_field"] is None, "no native field has AX focus", notes)
    return ok


ROWS = {
    "OP-01": row_op01, "OP-02": row_op02, "OP-03": row_op03, "OP-04": row_op04,
    "OP-05": row_op05, "OP-08": row_op08, "OP-06": row_op06, "OP-07": row_op07,
    "FR-01": row_fr01, "FR-02": row_fr02, "FR-02b": row_fr02b, "FR-03": row_fr03,
}


def sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def git(*args: str) -> str:
    return subprocess.run(["git", *args], cwd=ROOT, capture_output=True, text=True).stdout.strip()


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--issue", default="358")
    parser.add_argument("--rows", default=",".join(ROW_ORDER))
    parser.add_argument("--wait-front", type=float, default=120.0)
    args = parser.parse_args()
    rows = [r for r in ROW_ORDER if r in args.rows.split(",")]

    if not APP.exists():
        print(f"missing {APP}; run `cargo build -p owner-paths-demo` first", file=sys.stderr)
        return 2
    head = git("rev-parse", "HEAD")
    run_id = dt.datetime.now(dt.timezone.utc).strftime("%Y%m%dT%H%M%SZ")
    run_dir = ROOT / ".agent-state/issues" / args.issue / "e2e" / head[:12] / run_id
    run_dir.mkdir(parents=True)

    fresh = subprocess.run([str(ROOT / "tools/macos-ui-driver/verify-e2e-binary.sh")],
                           capture_output=True, text=True)
    r = Runner(run_dir, args.wait_front)
    doctor = r.drv("doctor", check=False)
    session = {
        "head": head, "origin_master": git("rev-parse", "origin/master"),
        "dirty": bool(git("status", "--porcelain")), "macos": platform.mac_ver()[0],
        "arch": platform.machine(), "driver_sha256": sha256(BIN),
        "driver_freshness": fresh.stdout.strip(), "doctor": doctor,
        "app_sha256": sha256(APP), "rows": rows,
    }
    if fresh.returncode != 0 or not (doctor.get("success") and doctor.get("accessibility")
                                     and doctor.get("screen_recording")):
        (run_dir / "session.json").write_text(json.dumps(session, indent=2))
        print("BLOCKED: driver freshness or doctor failed", file=sys.stderr)
        return 3

    results = []
    try:
        r.launch()
        session.update(pid=r.pid, window_id=r.wid)
        r.ensure_front()
        for row in rows:
            notes: list[str] = []
            started = time.time()
            try:
                status = "PASS" if ROWS[row](r, notes) else "FAIL"
            except Blocked as err:
                status, _ = "BLOCKED", notes.append(f"blocked: {err}")
            image = r.capture(row) if r.alive() else ""
            results.append({"row": row, "status": status, "known": KNOWN.get(row, ""),
                            "notes": notes, "image": image,
                            "seconds": round(time.time() - started, 1)})
            print(f"{row:7} {status:7} {KNOWN.get(row, '') and '(' + KNOWN[row] + ')'} "
                  f"{'; '.join(n for n in notes if not n.startswith('ok: ')) or 'all checks ok'}",
                  flush=True)
            if not r.alive():
                for rest in rows[rows.index(row) + 1:]:
                    results.append({"row": rest, "status": "NOT RUN", "known": "",
                                    "notes": ["demo process exited"], "image": "", "seconds": 0})
                break
    except Blocked as err:
        print(f"BLOCKED before rows: {err}", file=sys.stderr)
    finally:
        r.terminate()
        (run_dir / "session.json").write_text(json.dumps(session, indent=2))
        (run_dir / "results.json").write_text(json.dumps(results, indent=2))
        lines = ["| Row | Status | Notes | Image |", "|---|---|---|---|"]
        for res in results:
            status = res["status"] + (f" ({res['known']})" if res["known"] else "")
            lines.append(f"| {res['row']} | {status} | {'<br>'.join(res['notes'])} | {res['image']} |")
        (run_dir / "summary.md").write_text("\n".join(lines) + "\n")
        print(f"\nevidence: {run_dir}")
    return 0 if all(x["status"] == "PASS" or x["known"] for x in results) else 1


if __name__ == "__main__":
    sys.exit(main())
