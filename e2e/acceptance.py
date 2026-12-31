#!/usr/bin/python3 -I
"""Acceptance tests of docs/SPEC.md against the running program.

Runs inside a private X11 or Wayland server (see e2e/run.sh). Talks to the
program through its test socket, moves the real pointer and presses real
keys through e2e/input-helper.py, and reads the clipboard as a separate
client through probe/clipboard-helper.py. Prints one line per check and
exits with 1 if a check failed.
"""

import argparse
import json
import math
import os
import shutil
import socket
import struct
import subprocess
import sys
import time
import zlib

REPO = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
PYTHON = "/usr/bin/python3"
INPUT_HELPER = os.path.join(REPO, "e2e", "input-helper.py")
CLIPBOARD_HELPER = os.path.join(REPO, "probe", "clipboard-helper.py")
COLUMNS = 80
ROWS = 24
# Over SSH (--host-home): what the test interface cannot do, said as SKIP.
SKIP_TEST_3 = (
    "the code block is copied with its button in the agent panel; the test interface "
    "neither finds that button nor says which block was copied, and there is no local "
    "step for it in e2e/run.sh either (milestone 3)"
)
SKIP_TEST_4_AGENT = (
    "needs a real Claude Code or OpenCode on the host to attach the picture; the test "
    "host has none, and the user's is never used"
)


def small_png(width=16, height=16):
    """A picture as a screenshot tool puts it into the clipboard: a PNG."""

    def chunk(kind, data):
        body = kind + data
        return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body) & 0xFFFFFFFF)

    rows = b"".join(
        b"\x00" + bytes(value for x in range(width) for value in ((x * 16) % 256, (y * 16) % 256, 128))
        for y in range(height)
    )
    header = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", header)
        + chunk(b"IDAT", zlib.compress(rows))
        + chunk(b"IEND", b"")
    )


class Failure(Exception):
    """A check that did not hold; the message says what was seen."""


class Mimir:
    """The test socket of the program."""

    def __init__(self, path, patience):
        deadline = time.monotonic() + patience
        while True:
            self.socket = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            try:
                self.socket.connect(path)
                break
            except OSError as error:
                self.socket.close()
                if time.monotonic() > deadline:
                    raise Failure(f"no test socket at {path}: {error}")
                time.sleep(0.2)
        self.socket.settimeout(30)
        self.stream = self.socket.makefile("rwb")

    def ask(self, **request):
        self.stream.write(json.dumps(request).encode() + b"\n")
        self.stream.flush()
        line = self.stream.readline()
        if not line:
            raise Failure(f"the program closed the test socket after {request['type']}")
        return json.loads(line)

    def must(self, **request):
        response = self.ask(**request)
        if response["type"] == "error":
            raise Failure(f"{request['type']} failed: {response['message']}")
        return response

    def first_pane(self, patience=30):
        deadline = time.monotonic() + patience
        while time.monotonic() < deadline:
            panes = self.must(type="list_panes")["panes"]
            if panes:
                return panes[0]
            time.sleep(0.2)
        raise Failure("the program opened no pane")

    def geometry(self, pane, patience=30):
        """Where the grid of the pane is; waits until it has been painted."""
        deadline = time.monotonic() + patience
        while True:
            response = self.ask(type="pane_geometry", pane=pane)
            if response["type"] == "pane_geometry":
                return response
            if time.monotonic() > deadline:
                raise Failure(f"no geometry for pane {pane}: {response}")
            time.sleep(0.2)

    def window(self):
        return self.must(type="window_info")

    def type(self, pane, text):
        self.must(type="input", pane=pane, bytes=list(text.encode()))

    def screen(self, pane):
        return self.must(type="read_pane", pane=pane, scope="screen")["text"]

    def wait_for(self, what, condition, patience=30):
        """Polls `condition` until it returns something true."""
        deadline = time.monotonic() + patience
        while True:
            value = condition()
            if value:
                return value
            if time.monotonic() > deadline:
                raise Failure(f"waited {patience} s for {what}")
            time.sleep(0.1)


class Desktop:
    """The private server: real input and an independent view of the clipboard."""

    def __init__(self, kind, work):
        self.kind = kind
        self.work = work
        self.prefix = "x" if kind == "x11" else "wl"
        self.text_type = "UTF8_STRING" if kind == "x11" else "text/plain;charset=utf-8"
        self.serving = []

    def _run(self, helper, *arguments, timeout=180):
        command = [PYTHON, "-I", helper, *[str(argument) for argument in arguments]]
        done = subprocess.run(command, capture_output=True, timeout=timeout)
        if done.returncode != 0:
            raise Failure(
                f"{os.path.basename(helper)} {arguments[0]} failed with {done.returncode}: "
                f"{done.stderr.decode(errors='replace').strip()}"
            )
        return done.stdout

    def pointer(self, *steps):
        self._run(INPUT_HELPER, f"{self.prefix}-pointer", *steps)

    def hold_until(self, steps, done, what, patience):
        """Runs pointer steps that end with a button down and keeps it down
        until `done` says so. One call of the helper: under Wayland a virtual
        pointer cannot hold a button beyond the call that made it. The helper
        releases what it holds when it is told to stop.
        """
        command = [PYTHON, "-I", INPUT_HELPER, f"{self.prefix}-pointer"]
        command += [str(step) for step in steps]
        command += ["wait", str(int(patience * 1000) + 60000)]
        process = subprocess.Popen(command, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
        deadline = time.monotonic() + patience
        try:
            while not done():
                if process.poll() is not None:
                    raise Failure(
                        f"the pointer helper ended early: {process.stderr.read().decode().strip()}"
                    )
                if time.monotonic() > deadline:
                    raise Failure(f"waited {patience} s for {what}")
                time.sleep(0.1)
        finally:
            process.terminate()
            process.wait(timeout=30)

    def keys(self, *arguments):
        self._run(INPUT_HELPER, f"{self.prefix}-key", *arguments)

    def clipboard(self, selection):
        """The content of a selection as another program gets it."""
        out = os.path.join(self.work, f"{selection}.out")
        if os.path.exists(out):
            os.remove(out)
        self._run(
            CLIPBOARD_HELPER, f"{self.prefix}-paste", "--selection", selection,
            "--type", self.text_type, "--wait-ms", "5000", "--out", out,
        )
        with open(out, "rb") as file:
            return file.read()

    def offer(self, data, mime=None):
        """Puts `data` into the clipboard as another program would, as text
        or, with `mime`, as that type alone."""
        source = os.path.join(self.work, "offer.txt")
        ready = os.path.join(self.work, "offer.ready")
        with open(source, "wb") as file:
            file.write(data)
        if os.path.exists(ready):
            os.remove(ready)
        process = subprocess.Popen(
            [PYTHON, "-I", CLIPBOARD_HELPER, f"{self.prefix}-copy", "--type", mime or self.text_type,
             "--file", source, "--hold-ms", "120000", "--ready-file", ready],
            stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
        )
        self.serving.append(process)
        deadline = time.monotonic() + 20
        while not os.path.exists(ready):
            if process.poll() is not None or time.monotonic() > deadline:
                raise Failure(f"cannot offer clipboard content: {process.stderr.read().decode()}")
            time.sleep(0.1)

    def close(self):
        for process in self.serving:
            process.terminate()
            process.wait()


class Run:
    def __init__(self, arguments):
        self.work = arguments.work
        self.mimir = Mimir(arguments.socket, 60)
        self.desktop = Desktop(arguments.kind, arguments.work)
        self.kind = arguments.kind
        self.origin = (arguments.window_x, arguments.window_y)
        self.failed = 0
        # Over SSH: the home of the test host, where uploads land.
        self.host_home = arguments.host_home
        # Where the stand-in for xdg-open of this run writes what it was
        # asked to open (e2e/run.sh, e2e/ssh-accept.sh).
        self.opened = arguments.opened
        self.skipped = 0
        self.pane = self.mimir.first_pane()

    def check(self, name, action):
        started = time.monotonic()
        try:
            detail = action() or ""
            verdict = "PASS"
        except Failure as failure:
            detail = str(failure)
            verdict = "FAIL"
            self.failed += 1
        except subprocess.TimeoutExpired as expired:
            detail = f"timed out: {expired.cmd[2:4]}"
            verdict = "FAIL"
            self.failed += 1
        seconds = time.monotonic() - started
        print(f"{verdict}  {self.kind:<7}  {name:<46}  {detail}  ({seconds:.1f} s)", flush=True)
        return verdict == "PASS"

    def skip(self, name, reason):
        """A step this run cannot take, said with its reason; never a pass.
        Counted: where every test must run (--require-all, which the
        scripts give when MIMIR_REQUIRE_ALL=1) a skip fails the run."""
        self.skipped += 1
        print(f"SKIP  {self.kind:<7}  {name:<46}  {reason}", flush=True)

    # Where things are on the screen.

    def cell(self, row, column):
        """The middle of a cell of the pane in screen coordinates."""
        geometry = self.mimir.geometry(self.pane)
        x = self.origin[0] + geometry["x"] + (column + 0.5) * geometry["cell_width"]
        y = self.origin[1] + geometry["y"] + (row + 0.5) * geometry["line_height"]
        return f"{round(x)},{round(y)}"

    def rows_of(self, line):
        """How many rows a line takes in a grid of COLUMNS columns."""
        return max(1, math.ceil(len(line) / COLUMNS))

    def prompt_row(self):
        """The row of the screen on which the last line of the pane starts."""
        geometry = self.mimir.geometry(self.pane)
        if geometry["history"] > 0:
            lines = self.mimir.screen(self.pane).split("\n")
            return geometry["rows"] - self.rows_of(lines[-1])
        lines = self.mimir.screen(self.pane).split("\n")
        return sum(self.rows_of(line) for line in lines[:-1])

    def expect_clipboard(self, expected, what):
        for selection in ("clipboard", "primary"):
            got = self.desktop.clipboard(selection)
            if got != expected:
                dump = os.path.join(self.work, f"{what}-{selection}.got")
                with open(dump, "wb") as file:
                    file.write(got)
                raise Failure(
                    f"{selection}: expected {len(expected)} bytes, got {len(got)} (kept in {dump})"
                )
        own = self.mimir.must(type="read_clipboard")["text"]
        if own is None or own.encode() != expected:
            raise Failure("the program itself reports another clipboard content")

    def interrupt(self):
        """Ctrl+C, and the fresh prompt after it.

        The prompt is waited for: bash 5.2 takes what arrives in the first
        half millisecond after a Ctrl+C into the line it is just giving up,
        and then stands at `> `. Shown with a bare PTY, without Mimir: 60 of
        60 times with nothing between the two, never after 2 ms.
        """
        before = self.mimir.screen(self.pane)
        self.mimir.type(self.pane, "\x03")

        def fresh():
            now = self.mimir.screen(self.pane)
            return now != before and now.endswith("\n$")

        self.mimir.wait_for("a fresh prompt after Ctrl+C", fresh)

    # The steps.

    def prepare(self):
        """A pane of exactly 80 by 24 cells with a prompt."""
        geometry = self.mimir.geometry(self.pane)
        # The pane begins right of the sidebar and below its header.
        width = int(geometry["x"] + COLUMNS * geometry["cell_width"] + geometry["cell_width"] / 2)
        height = int(geometry["y"] + ROWS * geometry["line_height"] + geometry["line_height"] / 2)
        self.mimir.must(type="resize_window", width=width, height=height)

        def sized():
            now = self.mimir.geometry(self.pane)
            return (now["columns"], now["rows"]) == (COLUMNS, ROWS)

        self.mimir.wait_for("a grid of 80 by 24", sized)
        self.mimir.wait_for("the prompt", lambda: self.mimir.screen(self.pane).endswith("$"))
        # A click gives the window the keyboard where focus follows a click.
        self.desktop.pointer("move", self.cell(ROWS - 1, COLUMNS - 1), "press", 1, "release", 1)
        return f"window {width} by {height} pixels"

    def test_1(self):
        """300 characters of command line in 80 columns: copied as one line."""
        command = "".join(chr(ord("a") + index % 26) for index in range(300))
        self.mimir.type(self.pane, "clear\r")
        self.mimir.wait_for("an empty screen", lambda: self.mimir.screen(self.pane) == "$")
        # The first character comes from the real keyboard: under Wayland a
        # program may only set a selection after a real key press.
        self.desktop.keys("type", command[0])
        self.mimir.wait_for(
            "the typed key", lambda: self.mimir.screen(self.pane) == "$ " + command[0]
        )
        self.mimir.type(self.pane, command[1:])
        self.mimir.wait_for(
            "the command line", lambda: self.mimir.screen(self.pane) == "$ " + command
        )
        last = 2 + len(command) - 1
        self.desktop.pointer(
            "move", self.cell(0, 2), "press", 1,
            "move", self.cell(last // COLUMNS, last % COLUMNS), "--steps", 25, "--step-ms", 8,
            "wait", 200, "release", 1,
        )
        self.expect_clipboard(command.encode(), "test-1")
        # Leave a fresh prompt.
        self.interrupt()
        return "300 bytes on one line in clipboard and primary"

    def test_2_drag(self):
        """5,000 lines of output selected by dragging into the scrollback."""
        lines = [f"{index:05d} | äöü ✓ → │ {'x' * (10 + (index * 7) % 150)}" for index in range(5000)]
        fixture = os.path.join(self.work, "lines.txt")
        with open(fixture, "w", encoding="utf-8", newline="") as file:
            file.write("\n".join(lines) + "\n")
        expected = "\n".join(lines).encode()
        # The command first erases screen and scrollback (inside tmux `clear`
        # leaves the scrollback), so the output starts at the very top.
        # Enter comes from the real keyboard: that is where the program
        # notes the start of a command's output.
        self.mimir.type(self.pane, f"printf '\\033[H\\033[2J\\033[3J'; cat {fixture}")
        self.mimir.wait_for(
            "the typed command", lambda: self.mimir.screen(self.pane).endswith("lines.txt")
        )
        self.desktop.keys("key", "Return")
        ending = lines[-1] + "\n$"
        self.mimir.wait_for(
            "the end of the output", lambda: self.mimir.screen(self.pane).endswith(ending), 120
        )
        geometry = self.mimir.geometry(self.pane)
        history = geometry["history"]
        # From the last cell of the last output row to far above the pane;
        # the view scrolls by itself while the pointer stays there.
        above = f"{self.origin[0] + 40},{max(0, self.origin[1] - 400)}"
        started = time.monotonic()
        self.desktop.hold_until(
            ["move", self.cell(self.prompt_row() - 1, COLUMNS - 1), "press", 1,
             "move", above, "--steps", 20, "--step-ms", 8],
            lambda: self.mimir.geometry(self.pane)["display_offset"] == history,
            "the top of the scrollback",
            240,
        )
        seconds = time.monotonic() - started
        time.sleep(0.5)
        self.expect_clipboard(expected, "test-2-drag")
        return f"{len(expected)} bytes identical; {history} rows scrolled in {seconds:.0f} s"

    def test_2_command(self):
        """The same 5,000 lines through "copy output of the last command"."""
        with open(os.path.join(self.work, "lines.txt"), "rb") as file:
            expected = file.read().rstrip(b"\n")
        # Something else in the clipboard, so that the result is new.
        self.desktop.offer(b"not the output")
        # After the drag the pointer is above the window, and without a
        # window manager the keys go to the window under the pointer.
        self.desktop.pointer("move", self.cell(5, 5))
        # A key press brings the live screen back; End only moves the cursor.
        self.desktop.keys("key", "End")
        self.mimir.wait_for(
            "the live screen", lambda: self.mimir.geometry(self.pane)["display_offset"] == 0
        )
        # The menu opens at the pointer; its fourth entry is this command.
        geometry = self.mimir.geometry(self.pane)
        x = round(self.origin[0] + geometry["x"] + 80)
        y = round(self.origin[1] + geometry["y"] + 60)
        entry = f"{x + 30},{y + 1 + 4 + 3 * 26 + 13}"
        self.desktop.pointer(
            "move", f"{x},{y}", "press", 3, "release", 3, "wait", 300,
            "move", entry, "--steps", 5, "--step-ms", 10, "press", 1, "release", 1,
        )

        def copied():
            return self.mimir.must(type="read_clipboard")["text"] not in (None, "not the output")

        self.mimir.wait_for("the copy", copied)
        got = self.desktop.clipboard("clipboard")
        if got != expected:
            dump = os.path.join(self.work, "test-2-command.got")
            with open(dump, "wb") as file:
                file.write(got)
            raise Failure(f"expected {len(expected)} bytes, got {len(got)} (kept in {dump})")
        self.interrupt()
        return f"{len(expected)} bytes identical"

    def test_5(self):
        """40 pasted lines: nothing runs before Enter."""
        marks = os.path.join(self.work, "marks")
        os.makedirs(marks, exist_ok=True)
        for name in os.listdir(marks):
            os.remove(os.path.join(marks, name))
        text = "".join(f"touch {marks}/{index:02d}\n" for index in range(40))
        self.mimir.type(self.pane, "clear\r")
        self.mimir.wait_for("an empty screen", lambda: self.mimir.screen(self.pane) == "$")
        self.desktop.offer(text.encode())
        self.desktop.pointer("move", self.cell(5, 5), "press", 1, "release", 1)
        self.desktop.keys("chord", "ctrl+shift+v")
        self.mimir.wait_for(
            "the pasted text on the screen",
            lambda: f"touch {marks}/39" in self.mimir.screen(self.pane).replace("\n", ""),
        )
        # Proof by order, not by waiting: the shell takes its input in the
        # order it arrives. A `:` (a command that does nothing) typed behind
        # the paste is shown only once the shell has taken everything
        # before it; had a pasted line break been an Enter, its command had
        # run by then and its mark were there (finding TQ-4: a fixed sleep
        # of 1.5 s said nothing on a loaded machine).
        #
        # Where the sign is shown: the paste ends with a line break, so it
        # is the first character of a new line. 41 lines do not fit into 24
        # rows, and bash (readline) then writes every line past the last row
        # onto that row, one over the other: the sign stands over the first
        # character of line 39, "ouch …/39" behind it. Seen the same in raw
        # bytes of bash and in tmux as the terminal (docs/PROBE-RESULTS.md,
        # 26 December 2026); the sign is never at the end of the screen.
        def last_row():
            return self.mimir.screen(self.pane).rstrip("\n").split("\n")[-1]

        before = last_row()
        if before != f"touch {marks}/39":
            raise Failure(f"the last row before the sign is {before!r}")
        self.mimir.type(self.pane, ":")
        self.mimir.wait_for(
            "the sign typed behind the paste", lambda: last_row() == ":" + before[1:]
        )
        if os.listdir(marks):
            raise Failure(f"{len(os.listdir(marks))} of the pasted lines ran before Enter")
        self.desktop.keys("key", "Return")
        self.mimir.wait_for("the 40 commands", lambda: len(os.listdir(marks)) == 40, 30)
        if sorted(os.listdir(marks)) != [f"{index:02d}" for index in range(40)]:
            raise Failure(f"unexpected marks: {sorted(os.listdir(marks))}")
        return "nothing ran before Enter, all 40 lines after it"

    def test_6(self):
        """`!243` on the screen of a pane whose directory is a GitLab
        project, Ctrl and a click: the page of that merge request is handed
        to the program that opens addresses, and nothing else is.

        The program that opens addresses is a stand-in that the run
        names to Mimir (--test-link-opener): it opens nothing and writes
        down what it was given. The project is a directory the shell of the
        pane makes itself, with a remote that is contacted by nobody.
        """
        remote = "https://gitlab.example.org/group/project.git"
        expected = "https://gitlab.example.org/group/project/-/merge_requests/243"
        project = os.path.join(self.host_home or self.work, "project-6")
        shutil.rmtree(project, ignore_errors=True)
        if os.path.exists(self.opened):
            os.remove(self.opened)
        self.mimir.type(self.pane, "clear\r")
        self.mimir.wait_for("an empty screen", lambda: self.mimir.screen(self.pane) == "$")
        self.mimir.type(
            self.pane,
            f"git init -q {project} && cd {project} && git remote add origin {remote} && clear\r",
        )
        self.mimir.wait_for(
            "the project with its remote",
            lambda: os.path.isdir(os.path.join(project, ".git"))
            and self.mimir.screen(self.pane) == "$",
        )
        # In single quotes: bash would take `!243` for a line of its history.
        said = "see !243 here"
        self.mimir.type(self.pane, f"echo '{said}'\r")
        self.mimir.wait_for(
            "the reference on the screen",
            lambda: self.mimir.screen(self.pane) == f"$ echo '{said}'\n{said}\n$",
        )
        # The `!` of the line the shell printed is in column 4 of row 1.
        where = self.cell(1, 5)

        def opened():
            if not os.path.exists(self.opened):
                return []
            with open(self.opened, encoding="utf-8") as file:
                return file.read().split("\n")[:-1]

        def clicked_and_opened():
            # Mimir asks for the remote of the pane when Ctrl goes down, and
            # the reference is a link once the answer is there: so the click
            # is repeated until something was opened, never timed.
            self.desktop.pointer(
                "move", where, "wait", 300, "press", 1, "release", 1, "--hold", "ctrl"
            )
            return opened()

        self.mimir.wait_for("an address handed to the opener", clicked_and_opened, 60)
        # The stand-in writes the number of its words and then each: every
        # call got exactly the one address, whatever number of clicks it took.
        calls = opened()
        if len(calls) % 2 or any(
            calls[index : index + 2] != ["1", expected] for index in range(0, len(calls), 2)
        ):
            raise Failure(f"the opener was given {calls!r}, expected only {expected}")
        self.mimir.type(self.pane, "cd && clear\r")
        self.mimir.wait_for("an empty screen", lambda: self.mimir.screen(self.pane) == "$")
        return f"{expected} was handed to the opener, and nothing else"

    def test_4_upload(self):
        """A picture in the clipboard, pasted into a pane on a host: it lands
        on the host byte for byte and its path stands in the prompt, not run."""
        picture = small_png()
        uploads = os.path.join(self.host_home, ".cache", "mimir", "paste")

        def pictures():
            if not os.path.isdir(uploads):
                return set()
            return {name for name in os.listdir(uploads) if name.startswith("paste-")}

        before = pictures()
        self.mimir.type(self.pane, "clear\r")
        self.mimir.wait_for("an empty screen", lambda: self.mimir.screen(self.pane) == "$")
        self.desktop.offer(picture, mime="image/png")
        self.desktop.pointer("move", self.cell(5, 5), "press", 1, "release", 1)
        self.desktop.keys("chord", "ctrl+shift+v")
        new = self.mimir.wait_for("the picture on the host", lambda: pictures() - before, 60)
        if len(new) != 1:
            raise Failure(f"{len(new)} new files in the upload directory of the host")
        name = next(iter(new))
        self.mimir.wait_for(
            "the path in the prompt",
            lambda: name in self.mimir.screen(self.pane).replace("\n", ""),
        )
        # Typed without Enter: nothing ran, one prompt only. Proof by
        # order (finding TQ-4): a sign typed behind the path is shown only
        # after the shell has taken the path; had an Enter come with it,
        # the sign stood behind a second prompt.
        self.mimir.type(self.pane, "+")
        self.mimir.wait_for(
            "the sign typed behind the path",
            lambda: self.mimir.screen(self.pane).rstrip().endswith("+"),
        )
        screen = self.mimir.screen(self.pane)
        if not screen.startswith("$ ") or "\n$" in screen:
            raise Failure("the path was sent, not only typed into the prompt")
        with open(os.path.join(uploads, name), "rb") as file:
            got = file.read()
        if got != picture:
            raise Failure(f"expected {len(picture)} bytes on the host, got {len(got)}")
        self.interrupt()
        return f"{len(picture)} bytes identical on the host, path in the prompt, not run"

    def leave_a_mark(self):
        """Something on the screen to find again after a restart."""
        self.mimir.type(self.pane, "clear\r")
        self.mimir.wait_for("an empty screen", lambda: self.mimir.screen(self.pane) == "$")
        self.mimir.type(self.pane, "echo left-before-the-restart\r")
        self.mimir.wait_for(
            "the mark",
            lambda: self.mimir.screen(self.pane).count("left-before-the-restart") == 2,
        )
        return "typed"

    def found_again(self):
        """After a restart the pane shows the session that was left."""
        self.mimir.wait_for(
            "the screen from before the restart",
            lambda: self.mimir.screen(self.pane).count("left-before-the-restart") == 2,
        )
        self.mimir.type(self.pane, "echo still-alive\r")
        self.mimir.wait_for(
            "an answer of the shell from before",
            lambda: self.mimir.screen(self.pane).count("still-alive") == 2,
        )
        return "the shell from before the restart shows its screen and answers"


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--kind", choices=["x11", "wayland"], required=True)
    parser.add_argument("--socket", required=True, help="the test socket of the program")
    parser.add_argument("--work", required=True, help="directory for fixtures and results")
    parser.add_argument("--label", default="", help="put in front of the name of every check")
    parser.add_argument(
        "--phase", choices=["tests", "restored"], default="tests",
        help="tests: the acceptance tests; restored: only whether the session of the last run is back",
    )
    parser.add_argument(
        "--host-home", default=None,
        help="the pane is on the private test host with this home (e2e/ssh-accept.sh): "
        "adds test 4 and says as SKIP what cannot be checked",
    )
    parser.add_argument(
        "--opened", required=True,
        help="the file the stand-in for xdg-open of this run writes its words to (test 6)",
    )
    parser.add_argument(
        "--require-all", action="store_true",
        help="a SKIP fails the run (the scripts give this when MIMIR_REQUIRE_ALL=1)",
    )
    parser.add_argument("--window-x", type=int, default=0)
    parser.add_argument("--window-y", type=int, default=0)
    arguments = parser.parse_args()

    try:
        run = Run(arguments)
    except Failure as failure:
        print(f"FAIL  {arguments.kind:<7}  start  {failure}", flush=True)
        return 1
    label = arguments.label
    try:
        if arguments.phase == "restored":
            run.check(f"{label}session is back after a restart", run.found_again)
        elif run.check(f"{label}pane of 80 by 24 cells", run.prepare):
            run.check(f"{label}test 1: 300 characters by dragging", run.test_1)
            run.check(f"{label}test 2: 5000 lines by dragging", run.test_2_drag)
            run.check(f"{label}test 2: 5000 lines by command", run.test_2_command)
            if run.host_home:
                run.skip(f"{label}test 3: code block of an answer", SKIP_TEST_3)
                run.check(f"{label}test 4: picture onto the host", run.test_4_upload)
                run.skip(f"{label}test 4: the agent attaches it", SKIP_TEST_4_AGENT)
            run.check(f"{label}test 5: 40 pasted lines", run.test_5)
            run.check(f"{label}test 6: !243 opens the merge request", run.test_6)
            if label.startswith("tmux"):
                run.check(f"{label}a mark for after the restart", run.leave_a_mark)
    finally:
        run.desktop.close()
    if run.skipped and arguments.require_all:
        print(
            f"FAIL  {arguments.kind:<7}  {label}every test must run  "
            f"{run.skipped} skipped (MIMIR_REQUIRE_ALL=1)",
            flush=True,
        )
        return 1
    return 1 if run.failed else 0


if __name__ == "__main__":
    sys.exit(main())
