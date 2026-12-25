#!/usr/bin/env python3
"""Read the X11 input shape of the live input-region probe window.

Starts `window-input-region-probe --hold-forward`, waits until it reports the
Forward fixture, and checks what the X server holds: the shape has the holes
in it right after the mode was set, and moving the pointer over content and
off it again leaves the shape alone.

Needs an X server with XTEST and python3-xlib:

    xvfb-run -a python3 scripts/check-x11-input-shape.py <probe command...>
"""

from __future__ import annotations

import json
import subprocess
import sys
import threading
import time

from Xlib import X, display
from Xlib.ext import shape, xtest

TITLE = "NanaUI window input region probe"
WALL_CLOCK_SECONDS = 60


def find_window(node):
    if node.get_wm_name() == TITLE:
        return node
    for child in node.query_tree().children:
        found = find_window(child)
        if found is not None:
            return found
    return None


def input_shape(window) -> list[tuple[int, int, int, int]]:
    reply = window.shape_get_rectangles(shape.SK.Input)
    return [(r.x, r.y, r.width, r.height) for r in reply.rectangles]


def covers(rects, x: int, y: int) -> bool:
    return any(rx <= x < rx + w and ry <= y < ry + h for rx, ry, w, h in rects)


def main() -> int:
    if len(sys.argv) < 2:
        print(__doc__, file=sys.stderr)
        return 2
    probe = subprocess.Popen(
        [*sys.argv[1:], "--hold-forward", "5"], stdout=subprocess.PIPE, text=True
    )
    guard = threading.Timer(WALL_CLOCK_SECONDS, probe.kill)
    guard.start()
    try:
        reported = None
        for line in probe.stdout:
            print(line, end="")
            reported = json.loads(line)
            if reported.get("fixture", "").startswith("fixture-a"):
                break
        if not reported or not reported.get("passed"):
            print("the probe did not reach Forward", file=sys.stderr)
            return 1

        connection = display.Display()
        window = find_window(connection.screen().root)
        if window is None:
            print("the probe window is not on this display", file=sys.stderr)
            return 1
        before = input_shape(window)
        print("input shape:", before)
        failures = []
        # Window-local points: the pill (Client) and the backdrop (a hole).
        if not covers(before, 200, 150):
            failures.append("the pill does not take input")
        if covers(before, 40, 200):
            failures.append("the transparent backdrop takes input")

        for x, y in ((200, 150), (40, 200), (200, 150)):
            at = window.translate_coords(connection.screen().root, 0, 0)
            xtest.fake_input(connection, X.MotionNotify, x=x - at.x, y=y - at.y)
            connection.sync()
            time.sleep(0.4)
        after = input_shape(window)
        if after != before:
            failures.append(f"moving the pointer changed the shape to {after}")

        for line in probe.stdout:
            print(line, end="")
        if probe.wait() != 0:
            failures.append("the probe failed")
        for failure in failures:
            print("FAIL:", failure, file=sys.stderr)
        return 1 if failures else 0
    finally:
        guard.cancel()
        if probe.poll() is None:
            probe.kill()
            probe.wait()


if __name__ == "__main__":
    sys.exit(main())
