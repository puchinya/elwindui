#!/usr/bin/env python3
"""AppKit runner for NAT-11 of tests/e2e/native-appearance-theme-switch.md.

Switches the real macOS appearance while `appearance_follow` (crates/elwindui-custom-controls)
runs, and counts the `observe_platform_appearance` calls and the chrome's appearance refreshes of
each switch. It changes one OS setting (System Events `dark mode`), so run it only with the owner's
approval; the original value is restored and read back on every exit path.

Build first: cargo build -p elwindui-custom-controls --example appearance_follow
Usage:       python3 tests/e2e/native-appearance-theme-switch/run-appkit.py [--issue 316]

Evidence: .agent-state/issues/<issue>/e2e/<head>/<run-id>-nat11/ (session.json, results.json,
app.stderr, PNGs). Exit codes: 0 PASS; 1 FAIL; 2 BLOCKED.
"""

import argparse
import datetime as dt
import hashlib
import json
import os
import re
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
BIN = ROOT / "tools/macos-ui-driver/bin/macos-ui-driver"
APP = ROOT / "target/debug/examples/appearance_follow"
SETTLE = 2.5
LINE = re.compile(r"^\[appearance\] (\S+) calls=(\d+) prefers_dark=(\S+)$", re.M)
CHROME = re.compile(r"^\[perf\] invalidation_request .*caller=crates/elwindui-custom-controls/src/(\w+)\.rs", re.M)


class Blocked(Exception):
    pass


def sh(*args):
    return subprocess.run([str(a) for a in args], capture_output=True, text=True, cwd=ROOT)


def driver(*args):
    result = sh(BIN, *args)
    try:
        return json.loads(result.stdout)
    except json.JSONDecodeError:
        return {"success": False, "error": result.stdout + result.stderr}


def os_dark(value=None):
    tell = 'tell application "System Events" to tell appearance preferences to '
    if value is not None:
        sh("osascript", "-e", f"{tell}set dark mode to {str(value).lower()}")
    read = sh("osascript", "-e", f"{tell}get dark mode")
    if read.stdout.strip() not in ("true", "false"):
        raise Blocked(f"cannot read dark mode: {read.stderr.strip()}")
    dark = read.stdout.strip() == "true"
    if value is not None and dark != value:
        raise Blocked(f"dark mode did not change to {value}")
    return dark


def nodes(tree):
    stack = [tree.get("root")]
    while stack:
        node = stack.pop()
        if node:
            yield node
            stack += node.get("children", [])


class Run:
    def __init__(self, out):
        self.out, self.steps = out, []
        self.log = out / "app.stderr"
        self.app = subprocess.Popen(
            [str(APP)], cwd=ROOT, stdout=subprocess.DEVNULL, stderr=open(self.log, "w"),
            env={**os.environ, "ELWINDUI_PERF_TRACE": "1"},
        )
        deadline = time.time() + 20
        while not self.windows():
            if self.app.poll() is not None or time.time() > deadline:
                raise Blocked("appearance_follow shows no window")
            time.sleep(0.5)
        time.sleep(SETTLE)
        self.window = self.windows()[0]["window_id"]

    def windows(self):
        found = driver("list-windows", "--pid", self.app.pid).get("windows", [])
        return [w for w in found if w["layer"] == 0 and w["width"] > 200]

    def press(self, title):
        tree = driver("dump-tree", "--pid", self.app.pid, "--window-id", self.window)
        ids = [n.get("identifier") for n in nodes(tree)
               if n.get("role") == "AXButton" and title in (n.get("title"), n.get("description"))]
        if len(ids) != 1 or not ids[0]:
            raise Blocked(f"button {title!r}: {ids}")
        result = driver("click", "--pid", self.app.pid, "--window-id", self.window,
                        "--identifier", ids[0], "--via", "ax-press")
        if not result.get("success"):
            raise Blocked(f"press {title!r}: {result.get('error')}")

    def step(self, name, action, calls, dark, refresh):
        """Runs `action`, then compares what the app printed during it with the expectation.

        `refresh`: True = the chrome must refresh, False = it must not, None = not judged.
        """
        start = len(self.log.read_text())
        action()
        time.sleep(SETTLE)
        if self.app.poll() is not None:
            raise Blocked(f"{name}: the fixture exited with {self.app.returncode}")
        text = self.log.read_text()
        new = text[start:]
        last = LINE.findall(text)[-1]
        chrome = CHROME.findall(new)
        row = {
            "step": name,
            "os_dark": os_dark(),
            "observed": sum(event == "observed" for event, _, _ in LINE.findall(new)),
            "expected_observed": calls,
            "calls_total": int(last[1]),
            "prefers_dark": last[2],
            "expected_prefers_dark": f"Some({str(dark).lower()})",
            "chrome_refreshes": {name: chrome.count(name) for name in sorted(set(chrome))},
            "perf_lines": new.count("[perf]"),
        }
        row["ok"] = (
            row["observed"] == calls
            and row["prefers_dark"] == row["expected_prefers_dark"]
            and (refresh is None or bool(chrome) == refresh)
        )
        self.steps.append(row)
        print(json.dumps(row), flush=True)
        driver("capture-window", "--window-id", self.window, "--out",
               self.out / f"{len(self.steps):02}-{name}.png")


def scenario(run):
    light, dark = (lambda: os_dark(False)), (lambda: os_dark(True))
    press = lambda title: (lambda: run.press(title))
    # System: every OS switch is observed once and refreshes the chrome.
    run.step("system-os-dark", dark, 1, True, True)
    run.step("system-os-light", light, 1, False, True)
    # Forced Light: no OS switch is observed. Returning to System while the OS is dark is observed,
    # which shows that the OS mode had really changed under the forced appearance.
    run.step("force-light", press("Light"), 0, False, None)
    run.step("light-os-dark", dark, 0, False, False)
    run.step("light-os-light", light, 0, False, False)
    run.step("light-os-dark-again", dark, 0, False, False)
    run.step("light-to-system", press("System"), 1, True, True)
    # Forced Dark, the same the other way round.
    run.step("force-dark", press("Dark"), 0, True, None)
    run.step("dark-os-light", light, 0, True, False)
    run.step("dark-os-dark", dark, 0, True, False)
    run.step("dark-os-light-again", light, 0, True, False)
    run.step("dark-to-system", press("System"), 1, False, True)
    # The same subscription still works.
    run.step("system-os-dark-again", dark, 1, True, True)
    run.step("system-os-light-again", light, 1, False, True)
    return all(step["ok"] for step in run.steps)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--issue", default="316")
    args = parser.parse_args()
    head = sh("git", "rev-parse", "HEAD").stdout.strip()
    stamp = dt.datetime.now(dt.timezone.utc).strftime("%Y%m%dT%H%M%SZ")
    out = ROOT / ".agent-state/issues" / args.issue / "e2e" / head[:12] / f"{stamp}-nat11"
    out.mkdir(parents=True)
    status, note, run, original = "BLOCKED", "", None, None
    try:
        doctor = driver("doctor")
        fresh = sh(ROOT / "tools/macos-ui-driver/verify-e2e-binary.sh")
        original = os_dark()
        session = {
            "head": head,
            "dirty": sh("git", "status", "--porcelain").stdout,
            "macos": sh("sw_vers").stdout,
            "app_sha256": hashlib.sha256(APP.read_bytes()).hexdigest() if APP.exists() else None,
            "driver": fresh.stdout + fresh.stderr,
            "doctor": doctor,
            "original_dark_mode": original,
        }
        (out / "session.json").write_text(json.dumps(session, indent=1))
        if not APP.exists() or session["dirty"] or fresh.returncode != 0:
            raise Blocked("fixture not built, dirty worktree or stale driver")
        if not all(doctor.get(k) for k in ("success", "accessibility", "screen_recording")):
            raise Blocked("doctor")
        os_dark(False)
        time.sleep(SETTLE)
        run = Run(out)
        status = "PASS" if scenario(run) else "FAIL"
    except Blocked as error:
        note = str(error)
    finally:
        if run and run.app.poll() is None:
            driver("terminate", "--pid", run.app.pid, "--timeout", 5)
        if original is not None:
            restored = os_dark(original)
            print(f"dark mode restored to {restored}")
    (out / "results.json").write_text(
        json.dumps({"row": "NAT-11", "status": status, "note": note, "steps": run.steps if run else []}, indent=1)
    )
    print(f"NAT-11 {status} {note}\nevidence: {out}")
    return {"PASS": 0, "FAIL": 1}.get(status, 2)


if __name__ == "__main__":
    sys.exit(main())
