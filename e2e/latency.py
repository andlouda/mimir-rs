#!/usr/bin/env python3
"""How long a typed character takes to appear in a pane.

Measured from outside the program, the way a user meets it: a real key press
through XTEST in a private X server, and the time until the first pixel
changes where the character has to show. The pixels are read from the
framebuffer file of that server (Xvfb -fbdir), so nothing is asked of the
program or of the server while the clock runs.

    latency.py --socket PATH --framebuffer FILE --window-x X --window-y Y
               [--samples N] [--label TEXT] [--limit-ms MS]

Prints one line with the median, the 90th percentile and the longest time.
With --limit-ms the exit status is 1 if the 90th percentile is above it.
The input helper refuses every display that could be the user's session.
"""

import argparse
import importlib.util
import mmap
import os
import random
import statistics
import struct
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
PROMPT = 2  # the columns of "$ "
PER_LINE = 30  # characters typed before the line is emptied
GIVE_UP = 3.0  # seconds without a changed pixel count as no answer


def load(name, file):
    spec = importlib.util.spec_from_file_location(name, os.path.join(HERE, file))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class Framebuffer:
    """The screen of an Xvfb server, as it writes it with -fbdir (XWD)."""

    def __init__(self, path):
        with open(path, "rb") as file:
            self.map = mmap.mmap(file.fileno(), 0, access=mmap.ACCESS_READ)
        fields = struct.unpack(">25I", self.map[:100])
        header_size, self.width, self.height = fields[0], fields[4], fields[5]
        bits_per_pixel, self.bytes_per_line, colours = fields[11], fields[12], fields[19]
        if bits_per_pixel % 8:
            raise SystemExit(f"a framebuffer with {bits_per_pixel} bits per pixel is not read here")
        self.pixel = bits_per_pixel // 8
        self.start = header_size + colours * 12

    def area(self, x, y, width, height):
        """The bytes of a rectangle, row after row."""
        x, y = max(0, x), max(0, y)
        width, height = min(width, self.width - x), min(height, self.height - y)
        rows = []
        for row in range(y, y + height):
            begin = self.start + row * self.bytes_per_line + x * self.pixel
            rows.append(self.map[begin : begin + width * self.pixel])
        return b"".join(rows)


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--socket", required=True)
    parser.add_argument("--framebuffer", required=True)
    parser.add_argument("--window-x", type=int, default=0)
    parser.add_argument("--window-y", type=int, default=0)
    parser.add_argument("--samples", type=int, default=60)
    parser.add_argument("--label", default="")
    parser.add_argument("--limit-ms", type=float)
    parser.add_argument("--pid", type=int, help="the program: its processor time per key is reported")
    arguments = parser.parse_args()

    acceptance = load("acceptance", "acceptance.py")
    helper = load("input_helper", "input-helper.py")

    mimir = acceptance.Mimir(arguments.socket, 30)
    pane = mimir.first_pane()
    mimir.wait_for("the prompt", lambda: mimir.screen(pane).endswith("$"))
    mimir.type(pane, "clear\r")
    mimir.wait_for("an empty screen", lambda: mimir.screen(pane) == "$")
    geometry = mimir.geometry(pane)
    cell, line = geometry["cell_width"], geometry["line_height"]
    left = arguments.window_x + geometry["x"]
    top = arguments.window_y + geometry["y"]

    screen = Framebuffer(arguments.framebuffer)
    x = helper.X11(False)
    xtest = helper.XTest(x)
    keyboard = helper.XKeyboard(x, xtest)

    def watched(column):
        """The cell the character goes into and the one the cursor moves to."""
        return screen.area(round(left + column * cell), round(top), round(2 * cell), round(line))

    # A click gives the window the keyboard: a move, a press, a release.
    middle = (round(left + 40 * cell), round(top + 5 * line))
    xtest.fake(6, 0, *middle)
    xtest.fake(4, 1)
    xtest.fake(5, 1)
    time.sleep(0.5)

    def cpu_seconds():
        """Processor time the program has used so far, all threads together."""
        if arguments.pid is None:
            return None
        with open(f"/proc/{arguments.pid}/stat") as file:
            fields = file.read().rsplit(")", 1)[1].split()
        return (int(fields[11]) + int(fields[12])) / os.sysconf("SC_CLK_TCK")

    def cpu_by_thread():
        """Processor time of every thread of the program, by its name."""
        if arguments.pid is None:
            return {}
        used = {}
        tasks = f"/proc/{arguments.pid}/task"
        for task in os.listdir(tasks):
            try:
                with open(f"{tasks}/{task}/stat") as file:
                    name, rest = file.read().split("(", 1)[1].rsplit(")", 1)
            except OSError:
                continue
            fields = rest.split()
            name = name.rstrip("0123456789-:")
            used[name] = used.get(name, 0) + (int(fields[11]) + int(fields[12])) / os.sysconf("SC_CLK_TCK")
        return used

    times, unanswered = [], 0
    random.seed(1)
    cpu_before = cpu_seconds()
    threads_before = cpu_by_thread()
    for sample in range(arguments.samples):
        place = sample % PER_LINE
        if place == 0 and sample:
            mimir.type(pane, "\x15")  # Ctrl+U empties the line
            mimir.wait_for("an empty line", lambda: mimir.screen(pane) == "$")
        # The program is at rest before every key, as between the keys of
        # someone who types.
        time.sleep(random.uniform(0.12, 0.25))
        code, shift = keyboard.lookup(chr(ord("a") + sample % 26))
        before = watched(PROMPT + place)
        keyboard.send_key(code, True)
        pressed = time.perf_counter()
        deadline = pressed + GIVE_UP
        shown = None
        while time.perf_counter() < deadline:
            if watched(PROMPT + place) != before:
                shown = time.perf_counter()
                break
            time.sleep(0.0005)
        keyboard.send_key(code, False)
        if shown is None:
            unanswered += 1
        else:
            times.append((shown - pressed) * 1000)

    x.sync()
    cpu = ""
    if cpu_before is not None:
        per_key = (cpu_seconds() - cpu_before) / arguments.samples * 1000
        cpu = f", {per_key:.0f} ms of processor time per key"
        after = cpu_by_thread()
        shares = sorted(
            ((after[name] - threads_before.get(name, 0)) / arguments.samples * 1000, name) for name in after
        )
        cpu += " (" + ", ".join(f"{name} {share:.1f}" for share, name in reversed(shares) if share >= 0.3) + ")"
    if not times:
        print(f"LATENCY {arguments.label}: no key was answered within {GIVE_UP} s")
        return 1
    times.sort()
    median = statistics.median(times)
    ninety = times[min(len(times) - 1, int(len(times) * 0.9))]
    print(
        f"LATENCY {arguments.label}: median {median:.0f} ms, 90 % under {ninety:.0f} ms, "
        f"longest {times[-1]:.0f} ms, shortest {times[0]:.0f} ms "
        f"({len(times)} keys, {unanswered} without an answer){cpu}"
    )
    if unanswered or (arguments.limit_ms is not None and ninety > arguments.limit_ms):
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
