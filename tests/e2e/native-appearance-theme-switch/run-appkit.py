#!/usr/bin/env python3
"""AppKit runner for NAT-11 of tests/e2e/native-appearance-theme-switch.md.

Switches the real macOS appearance while the `appearance_follow` example of docking-demo runs. For
each switch it counts the `observe_platform_appearance` calls and the repaint requests in the
fixture's trace, then presses **Sample** and reads the effective value and the chrome fills of that
moment. It changes one OS setting (System Events `dark mode`), so run it only with the owner's
approval; the original value is restored and read back on every exit path.

Usage, from a clean worktree (the runner builds the fixture itself):
    python3 tests/e2e/native-appearance-theme-switch/run-appkit.py [--issue 316]

Evidence: .agent-state/issues/<issue>/e2e/<head>/<run-id>-nat11/ (session.json, build.log,
results.json, app.stderr, PNGs). Exit codes: 0 PASS; 1 FAIL; 2 BLOCKED (missing evidence, a failed
cleanup or restore, or an unusable host). Tests of the judgements: test_run_appkit.py.
"""

import argparse
import datetime as dt
import hashlib
import itertools
import json
import os
import re
import signal
import struct
import subprocess
import sys
import threading
import time
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
BIN = ROOT / "tools/macos-ui-driver/bin/macos-ui-driver"
APP = ROOT / "target/debug/examples/appearance_follow"
BUILD = ["cargo", "build", "-p", "docking-demo", "--example", "appearance_follow"]
SETTLE = 2.5
SAMPLE_TIMEOUT = 5
OBSERVED = re.compile(r"^\[appearance\] observed ", re.M)
SET = re.compile(r"^\[appearance\] set=(\w+)$", re.M)
SAMPLE = re.compile(r"^\[sample\] (seq=.*)$", re.M)
INVALIDATION = re.compile(r"^\[perf\] invalidation_request .*\bgroup=(\d+) ", re.M)
CHROMES = ("tabs", "splitter", "docking")
# (dark, light) fills: CustomGridSplitter's grip and the docking runtime's content header.
FILLS = {"splitter": ("ffffff8b", "00000072"), "docking": ("ffffff0f", "ffffffb3")}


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


def is_png(path):
    """Whether `path` is a complete PNG: every chunk is present, in order and with a correct
    CRC, and the image data decodes to the declared size."""
    data = path.read_bytes() if path.is_file() else b""
    if not data.startswith(b"\x89PNG\r\n\x1a\n"):
        return False
    at, kind, kinds, header, image = 8, b"", [], b"", b""
    while at + 12 <= len(data) and kind != b"IEND":
        size = struct.unpack(">I", data[at:at + 4])[0]
        kind, end = data[at + 4:at + 8], at + 8 + size
        if data[end:end + 4] != struct.pack(">I", zlib.crc32(data[at + 4:end])):
            return False
        if kind == b"IHDR":
            header = data[at + 8:end]
        elif kind == b"IDAT":
            image += data[at + 8:end]
        kinds.append(kind)
        at = end + 4
    if kind != b"IEND" or size or at != len(data):  # an empty IEND ends the file
        return False
    data_runs = [k for k, _ in itertools.groupby(kinds)].count(b"IDAT")
    return (kinds[0] == b"IHDR" and kinds.count(b"IHDR") == 1 and data_runs == 1
            and decodes(header, image))


def decodes(header, image):
    """Whether the IDAT data `image` inflates to exactly the rows that the IHDR data `header`
    declares. Only what the driver writes is supported: direct color, not interlaced."""
    if len(header) != 13:
        return False
    width, height, depth, color, *methods = struct.unpack(">IIBBBBB", header)
    channels = {0: 1, 2: 3, 4: 2, 6: 4}.get(color)
    if not width or not height or depth not in (8, 16) or not channels or any(methods):
        return False
    row = 1 + width * channels * depth // 8  # the filter type, then the pixels
    stream = zlib.decompressobj()
    try:
        rows = stream.decompress(image, row * height + 1)
    except (zlib.error, OverflowError):  # the latter: an absurd declared size
        return False
    return stream.eof and len(rows) == row * height and max(rows[::row]) <= 4


def parse_samples(text):
    """The complete `[sample]` lines of `text`, as dicts."""
    samples = []
    for line in SAMPLE.findall(text):
        fields = dict(part.partition("=")[::2] for part in line.split(" "))
        if "docking_fills" not in fields:
            continue
        sample = {key: fields[key] for key in ("setting", "prefers_dark")}
        sample |= {key: int(fields[key]) for key in ("seq", "calls")}
        sample["groups"] = {c: {int(i) for i in fields[c].split(",") if i} for c in CHROMES}
        sample["fills"] = {c: set(filter(None, fields[f"{c}_fills"].split(","))) for c in FILLS}
        samples.append(sample)
    return samples


def judge(new, before, after, *, calls, setting, dark, refresh, pressed=None):
    """The problems of one step; an empty list is a PASS.

    `new` is the trace between the action and the sample; `before` and `after` are the samples around
    the step. `refresh`: True = every chrome must repaint, False = nothing may be requested, None =
    not judged. `pressed` is the appearance button that the step used, if any.
    """
    problems = []

    def expect(what, actual, expected):
        if actual != expected:
            problems.append(f"{what}: {actual!r}, expected {expected!r}")

    expect("sample seq", after["seq"], before["seq"] + 1)
    expect("observed calls", len(OBSERVED.findall(new)), calls)
    # Also catches a call that arrived outside the measured part.
    expect("calls between samples", after["calls"] - before["calls"], calls)
    expect("appearance setting", after["setting"], setting)
    expect("effective value", after["prefers_dark"], f"Some({str(dark).lower()})")
    expect("set records", SET.findall(new), [pressed] if pressed else [])
    for chrome, (dark_fill, light_fill) in FILLS.items():
        wanted, stale = (dark_fill, light_fill) if dark else (light_fill, dark_fill)
        if wanted not in after["fills"][chrome] or stale in after["fills"][chrome]:
            problems.append(f"{chrome} fills {sorted(after['fills'][chrome])}, expected {wanted}")
    if refresh:
        repainted = set(map(int, INVALIDATION.findall(new)))
        for chrome in CHROMES:
            if not repainted & (before["groups"][chrome] | after["groups"][chrome]):
                problems.append(f"{chrome} did not repaint")
    elif refresh is False:
        expect("[perf] lines", new.count("[perf]"), 0)
    return problems


class Run:
    def __init__(self, out):
        self.out, self.steps, self.last = out, [], None
        self.log = out / "app.stderr"
        self.app = self.window = None

    def start(self):
        with open(self.log, "w") as log:
            self.app = subprocess.Popen(
                [str(APP)], cwd=ROOT, stdout=subprocess.DEVNULL, stderr=log,
                env={**os.environ, "ELWINDUI_PERF_TRACE": "1"},
            )
        deadline = time.time() + 20
        while not self.windows():
            if not self.alive() or time.time() > deadline:
                raise Blocked("appearance_follow shows no window")
            time.sleep(0.5)
        time.sleep(SETTLE)
        self.window = self.windows()[0]["window_id"]

    def stop(self):
        """Ends the fixture and returns the problem, if it did not end cleanly."""
        if self.app is None:
            return None
        if not self.alive():
            return f"the fixture had already exited with {self.app.returncode}"
        # Reaps the child as soon as it exits: the driver still sees an unreaped one as running.
        threading.Thread(target=self.app.wait, daemon=True).start()
        try:
            result = driver("terminate", "--pid", self.app.pid, "--timeout", 5)
        except Exception as error:  # noqa: BLE001 -- the fixture must end even without the driver
            result = {"success": False, "error": repr(error)}
        try:
            self.app.wait(5)
        except subprocess.TimeoutExpired:
            self.app.kill()
            self.app.wait(5)
            return f"the fixture had to be killed: {result}"
        if not (result.get("success") and result.get("terminated")) or result.get("forced"):
            return f"terminate did not confirm a clean exit: {result}"
        return None

    def alive(self):
        return self.app.poll() is None

    def text(self):
        return self.log.read_text()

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

    def capture(self, path):
        return driver("capture-window", "--window-id", self.window, "--out", path)

    def sample(self):
        """Presses **Sample** and returns the one new sample that it printed."""
        start = len(self.text())
        self.press("Sample")
        deadline = time.time() + SAMPLE_TIMEOUT
        while not (found := parse_samples(self.text()[start:])):
            if time.time() >= deadline:
                raise Blocked("no new sample after Sample was pressed")
            time.sleep(0.1)
        time.sleep(SETTLE / 5)  # keeps anything the press itself causes out of the next step
        return found[-1]

    def baseline(self):
        self.last = self.sample()
        if self.last["setting"] != "System" or self.last["prefers_dark"] != "Some(false)":
            raise Blocked(f"unexpected start state: {self.last}")
        missing = [c for c in CHROMES if not self.last["groups"][c]]
        if missing:
            raise Blocked(f"the fixture shows no {missing}")

    def step(self, name, action, *, os_is, calls, setting, dark, refresh, pressed=None):
        start = len(self.text())
        action()
        time.sleep(SETTLE)
        new = self.text()[start:]
        if not self.alive():
            raise Blocked(f"{name}: the fixture exited")
        before, self.last = self.last, self.sample()
        problems = judge(new, before, self.last, calls=calls, setting=setting, dark=dark,
                         refresh=refresh, pressed=pressed)
        if os_dark() != os_is:
            problems.append(f"the OS dark mode is not {os_is}")
        repainted = set(map(int, INVALIDATION.findall(new)))
        row = {
            "step": name, "os_dark": os_is, "observed": len(OBSERVED.findall(new)),
            "expected_observed": calls, "perf_lines": new.count("[perf]"),
            "repainted": {c: len(repainted & (before["groups"][c] | self.last["groups"][c]))
                          for c in CHROMES},
            "sample": {k: self.last[k] for k in ("seq", "setting", "prefers_dark", "calls")}
            | {"fills": {c: sorted(f) for c, f in self.last["fills"].items()}},
            "problems": problems, "ok": not problems,
        }
        self.steps.append(row)
        print(json.dumps(row), flush=True)
        path = self.out / f"{len(self.steps):02}-{name}.png"
        result = self.capture(path)
        if not result.get("success") or not is_png(path):
            row["ok"] = False
            raise Blocked(f"{name}: no usable capture: {result}")


STEPS = 14


def scenario(run):
    def switch(name, to_dark, **expected):
        run.step(name, lambda: os_dark(to_dark), os_is=to_dark, **expected)

    def press(name, title, os_is, **expected):
        run.step(name, lambda: run.press(title), os_is=os_is, setting=title, pressed=title, **expected)

    system = {"setting": "System", "calls": 1, "refresh": True}
    forced = {"calls": 0, "refresh": False}
    run.baseline()
    # System: every OS switch is observed once and repaints every chrome.
    switch("system-os-dark", True, dark=True, **system)
    switch("system-os-light", False, dark=False, **system)
    # Forced Light: no OS switch is observed. Returning to System while the OS is dark is observed,
    # which shows that the OS mode had really changed under the forced appearance.
    press("force-light", "Light", False, calls=0, dark=False, refresh=None)
    switch("light-os-dark", True, setting="Light", dark=False, **forced)
    switch("light-os-light", False, setting="Light", dark=False, **forced)
    switch("light-os-dark-again", True, setting="Light", dark=False, **forced)
    press("light-to-system", "System", True, calls=1, dark=True, refresh=True)
    # Forced Dark, the same the other way round.
    press("force-dark", "Dark", True, calls=0, dark=True, refresh=None)
    switch("dark-os-light", False, setting="Dark", dark=True, **forced)
    switch("dark-os-dark", True, setting="Dark", dark=True, **forced)
    switch("dark-os-light-again", False, setting="Dark", dark=True, **forced)
    press("dark-to-system", "System", False, calls=1, dark=False, refresh=True)
    # The same subscription still works.
    switch("system-os-dark-again", True, dark=True, **system)
    switch("system-os-light-again", False, dark=False, **system)


def prepare(out, session):
    """Builds the fixture from a clean HEAD and checks the host."""
    fresh = sh(ROOT / "tools/macos-ui-driver/verify-e2e-binary.sh")
    session["driver"] = fresh.stdout + fresh.stderr
    session["doctor"] = doctor = driver("doctor")
    session["macos"] = sh("sw_vers").stdout
    session["dirty"] = sh("git", "status", "--porcelain").stdout
    if session["dirty"]:
        raise Blocked("dirty worktree")
    build = sh(*BUILD)
    (out / "build.log").write_text(f"$ {' '.join(BUILD)}\n{build.stdout}{build.stderr}")
    session |= {"build": " ".join(BUILD), "build_exit": build.returncode}
    if build.returncode != 0:
        raise Blocked("the fixture build failed (build.log)")
    session["app_sha256"] = hashlib.sha256(APP.read_bytes()).hexdigest()
    if fresh.returncode != 0:
        raise Blocked("stale driver")
    if not all(doctor.get(k) for k in ("success", "accessibility", "screen_recording")):
        raise Blocked("doctor")


def execute(run, session):
    """Runs the row; whatever happens, ends the fixture and restores the OS appearance."""
    problems, original = [], None
    try:
        original = session["original_dark_mode"] = os_dark()
        os_dark(False)
        time.sleep(SETTLE)
        run.start()
        scenario(run)
    except Exception as error:  # noqa: BLE001 -- any failure is reported as BLOCKED
        problems.append(str(error) if isinstance(error, Blocked) else repr(error))
    finally:
        try:
            problem = run.stop()
        except Exception as error:  # noqa: BLE001
            problem = f"cleanup: {error!r}"
        if problem:
            problems.append(problem)
        if original is not None:
            try:
                session["restored_dark_mode"] = os_dark(original)
            except Exception as error:  # noqa: BLE001
                problems.append(f"the OS appearance was NOT restored to dark={original}: {error}")
    if problems:
        return "BLOCKED", problems
    passed = len(run.steps) == STEPS and all(step["ok"] for step in run.steps)
    return ("PASS" if passed else "FAIL"), problems


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--issue", default="316")
    args = parser.parse_args()
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(2))  # so that `execute` still cleans up
    head = sh("git", "rev-parse", "HEAD").stdout.strip()
    stamp = dt.datetime.now(dt.timezone.utc).strftime("%Y%m%dT%H%M%SZ")
    out = ROOT / ".agent-state/issues" / args.issue / "e2e" / head[:12] / f"{stamp}-nat11"
    out.mkdir(parents=True)
    session, run = {"head": head}, Run(out)
    status, problems = "BLOCKED", ["interrupted"]
    try:
        prepare(out, session)
        status, problems = execute(run, session)
        if sh("git", "rev-parse", "HEAD").stdout.strip() != head:
            status, problems = "BLOCKED", problems + ["HEAD changed during the run"]
    except Blocked as error:
        problems = [str(error)]
    finally:
        (out / "session.json").write_text(json.dumps(session, indent=1))
        (out / "results.json").write_text(json.dumps(
            {"row": "NAT-11", "status": status, "problems": problems, "steps": run.steps}, indent=1))
    print(f"NAT-11 {status} {problems}\ndark mode restored to {session.get('restored_dark_mode')}"
          f"\nevidence: {out}")
    return {"PASS": 0, "FAIL": 1}.get(status, 2)


if __name__ == "__main__":
    sys.exit(main())
