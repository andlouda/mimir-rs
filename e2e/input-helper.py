#!/usr/bin/env python3
"""Real pointer and keyboard input for the whole-application tests.

The tests start Mimir under a private Xvfb or a private headless labwc (see
`probe/headless.sh`) and have to operate it the way a user does: drag with
the mouse, press Ctrl+Shift+V, type. The development machine has no xdotool,
wtype or ydotool, and the tests may not install packages. This file therefore
speaks just enough of the X11 and Wayland wire protocols to stand in for
them, using only the Python standard library. The protocol code comes from
`probe/clipboard-helper.py`; the two files stay independent of each other.

Commands:
  x-pointer   pointer steps through the XTEST extension
  x-key       chords, keys and text through XTEST, by the server's key mapping
  x-window    position and size of a top-level window, as JSON
  wl-pointer  pointer steps through zwlr_virtual_pointer_v1
  wl-key      chords, keys and text through zwp_virtual_keyboard_v1

Pointer steps, executed in order:
  move X,Y [--steps N] [--step-ms MS]
            absolute position in pixels of the screen. With --steps the way
            from the previous position is split into N motion events, MS
            milliseconds apart (default 10): a drag is many small moves.
            A position outside of the screen ends on its edge, because the
            X server and the compositor keep the pointer on the screen.
  press B   release B   click B
            1 left, 2 middle, 3 right, 8 back, 9 forward. 4 5 6 7 are the
            wheel up, down, left and right: `press` and `click` turn it one
            notch, `release` does nothing.
  wait MS

Key steps, executed in order:
  chord MODS+KEY   for example ctrl+shift+v; modifiers: shift ctrl alt super
  key NAME         one key: a character, or Return, Escape, Tab, BackSpace,
                   Delete, Insert, Home, End, Page_Up, Page_Down, Left, Right,
                   Up, Down, F1 to F12, space (case ignored; also enter, esc)
  type TEXT        every character as one key; a newline is Return, a tab Tab
  wait MS

The options of a command may stand before, between or after the steps.

Safety: the session of the user must never receive synthetic input. The X
display :0 and a Wayland socket below /run/user are refused, whatever is
said. An X display below :90 and a Wayland socket outside of target/ and
/tmp are refused unless --i-know-this-is-a-test-server is given.

Exit status: 0 done, 2 usage or protocol error, 3 not available (no such
window, or the server lacks an extension or a key that the command needs),
4 refused target, 5 timed out.
"""

import argparse
import json
import os
import re
import select
import signal
import socket
import struct
import sys
import time

EXIT_OK = 0
EXIT_ERROR = 2
EXIT_NOT_AVAILABLE = 3
EXIT_REFUSED = 4
EXIT_TIMEOUT = 5

OVERRIDE = "--i-know-this-is-a-test-server"
SERVER_TIMEOUT = 10  # seconds to wait for any answer of a server
DEFAULT_STEP_MS = 10


class ProbeError(Exception):
    def __init__(self, message, status=EXIT_ERROR):
        super().__init__(message)
        self.status = status


def note(message):
    print(f"input-helper: {message}", file=sys.stderr, flush=True)


def pad4(length):
    return (4 - length % 4) % 4


def pause(milliseconds):
    if milliseconds > 0:
        time.sleep(milliseconds / 1000)


def timestamp():
    """Milliseconds for the time argument of Wayland input requests."""
    return int(time.monotonic() * 1000) & 0xFFFFFFFF


# --------------------------------------------------------------------------
# Safety: only private test servers
# --------------------------------------------------------------------------


def is_inside(path, root):
    return path == root or path.startswith(root.rstrip("/") + "/")


def private_roots():
    """The directories below which a Wayland socket counts as a test server."""
    repo = os.path.dirname(os.path.dirname(os.path.realpath(__file__)))
    roots = [os.path.join(repo, "target")]
    # Tests started from a git worktree may keep their work directories in
    # target/ of the main checkout: one shared target/ is a rule on the
    # development machine. In a worktree `.git` is a file that names it.
    try:
        with open(os.path.join(repo, ".git"), encoding="utf-8") as handle:
            pointer = handle.read().strip()
    except OSError:  # a directory in the main checkout, or no git at all
        pointer = ""
    marker = "/.git/worktrees/"
    if pointer.startswith("gitdir: ") and marker in pointer:
        roots.append(os.path.join(pointer[len("gitdir: ") :].split(marker)[0], "target"))
    roots.append("/tmp")
    return [os.path.realpath(root) for root in roots]


def checked_x_display(override):
    """The number of the X display in DISPLAY, if it may receive input."""
    display = os.environ.get("DISPLAY", "")
    match = re.fullmatch(r":(\d+)(\.0)?", display)
    if not match:
        raise ProbeError(
            f"refusing DISPLAY={display!r}: only a local display :N with screen 0 can be a test server",
            EXIT_REFUSED,
        )
    number = int(match.group(1))
    if number == 0:
        raise ProbeError(
            "refusing DISPLAY=:0: that is the session of the user, and no option allows it", EXIT_REFUSED
        )
    if number < 90 and not override:
        raise ProbeError(
            f"refusing DISPLAY=:{number}: a display below :90 may be the session of a user, "
            f"the test servers use :91 to :99 ({OVERRIDE} overrides)",
            EXIT_REFUSED,
        )
    return number


def checked_wayland_socket(override):
    """The path of the socket in WAYLAND_DISPLAY, if it may receive input.

    The name alone says nothing: a private compositor in a fresh
    XDG_RUNTIME_DIR calls its socket wayland-0 just like the session of the
    user does. What counts is where the socket lies.
    """
    display = os.environ.get("WAYLAND_DISPLAY")
    if not display:
        raise ProbeError("WAYLAND_DISPLAY is not set")
    if os.path.isabs(display):
        path = display
    else:
        runtime_dir = os.environ.get("XDG_RUNTIME_DIR")
        if not runtime_dir:
            raise ProbeError("XDG_RUNTIME_DIR is not set")
        path = os.path.join(runtime_dir, display)
    real = os.path.realpath(path)
    if is_inside(real, "/run/user"):
        raise ProbeError(
            f"refusing {path}: a socket below /run/user is the session of a user, and no option allows it",
            EXIT_REFUSED,
        )
    roots = private_roots()
    if not override and not any(is_inside(real, root) for root in roots):
        raise ProbeError(
            f"refusing {path}: the test servers live below {' or '.join(roots)} ({OVERRIDE} overrides)",
            EXIT_REFUSED,
        )
    return path


# --------------------------------------------------------------------------
# Keys
# --------------------------------------------------------------------------

# A key is written as one character (a key that types it) or as one of the
# names below (a key without a character).
#
# Name -> (X KEYSYM, XKB key name, Linux key code). KEYSYMs are those of
# X11/keysymdef.h, key names those of xkb/keycodes/evdev, key codes those of
# linux/input-event-codes.h; the XKB code of a key is its Linux code plus 8.
NAMED_KEYS = {
    "Escape": (0xFF1B, "ESC", 1),
    "BackSpace": (0xFF08, "BKSP", 14),
    "Tab": (0xFF09, "TAB", 15),
    "Return": (0xFF0D, "RTRN", 28),
    "Control_L": (0xFFE3, "LCTL", 29),
    "Shift_L": (0xFFE1, "LFSH", 42),
    "Alt_L": (0xFFE9, "LALT", 56),
    "Home": (0xFF50, "HOME", 102),
    "Up": (0xFF52, "UP", 103),
    "Prior": (0xFF55, "PGUP", 104),
    "Left": (0xFF51, "LEFT", 105),
    "Right": (0xFF53, "RGHT", 106),
    "End": (0xFF57, "END", 107),
    "Down": (0xFF54, "DOWN", 108),
    "Next": (0xFF56, "PGDN", 109),
    "Insert": (0xFF63, "INS", 110),
    "Delete": (0xFFFF, "DELE", 111),
    "Super_L": (0xFFEB, "LWIN", 125),
}
for _number in range(1, 13):
    # F1 to F10 have the Linux codes 59 to 68, F11 and F12 have 87 and 88.
    NAMED_KEYS[f"F{_number}"] = (
        0xFFBD + _number,
        f"FK{_number:02d}",
        58 + _number if _number <= 10 else 76 + _number,
    )

# What the command line accepts for a key, in lower case.
KEY_NAMES = {name.lower(): name for name in NAMED_KEYS}
KEY_NAMES.update(
    {
        "enter": "Return",
        "esc": "Escape",
        "del": "Delete",
        "ins": "Insert",
        "page_up": "Prior",
        "pageup": "Prior",
        "pgup": "Prior",
        "page_down": "Next",
        "pagedown": "Next",
        "pgdn": "Next",
        "shift": "Shift_L",
        "ctrl": "Control_L",
        "control": "Control_L",
        "alt": "Alt_L",
        "super": "Super_L",
        "space": " ",
    }
)

# Modifier of a chord -> (its key, its bit in an XKB modifier mask). The eight
# real modifiers have fixed bits in every keymap: Shift 0, Lock 1, Control 2,
# Mod1 3 (Alt), Mod2 4, Mod3 5, Mod4 6 (Super), Mod5 7.
MODIFIERS = {
    "shift": ("Shift_L", 1 << 0),
    "ctrl": ("Control_L", 1 << 2),
    "alt": ("Alt_L", 1 << 3),
    "super": ("Super_L", 1 << 6),
}
MODIFIER_ALIASES = {"control": "ctrl", "win": "super"}
MODIFIER_OF_KEY = {key: name for name, (key, _) in MODIFIERS.items()}

# The character keys of the US layout, from xkb/symbols/us: (Linux code of
# the first key, XKB key names, characters, characters with Shift).
US_ROWS = (
    (41, ["TLDE"], "`", "~"),
    (2, [f"AE{n:02d}" for n in range(1, 13)], "1234567890-=", "!@#$%^&*()_+"),
    (16, [f"AD{n:02d}" for n in range(1, 13)], "qwertyuiop[]", "QWERTYUIOP{}"),
    (30, [f"AC{n:02d}" for n in range(1, 12)], "asdfghjkl;'", 'ASDFGHJKL:"'),
    (43, ["BKSL"], "\\", "|"),
    (44, [f"AB{n:02d}" for n in range(1, 11)], "zxcvbnm,./", "ZXCVBNM<>?"),
)
# XKB names of the KEYSYMs that are no letter and no digit.
PUNCTUATION = {
    "`": "grave",
    "~": "asciitilde",
    "!": "exclam",
    "@": "at",
    "#": "numbersign",
    "$": "dollar",
    "%": "percent",
    "^": "asciicircum",
    "&": "ampersand",
    "*": "asterisk",
    "(": "parenleft",
    ")": "parenright",
    "-": "minus",
    "_": "underscore",
    "=": "equal",
    "+": "plus",
    "[": "bracketleft",
    "{": "braceleft",
    "]": "bracketright",
    "}": "braceright",
    ";": "semicolon",
    ":": "colon",
    "'": "apostrophe",
    '"': "quotedbl",
    ",": "comma",
    "<": "less",
    ".": "period",
    ">": "greater",
    "/": "slash",
    "?": "question",
    "\\": "backslash",
    "|": "bar",
}
# Linux key codes that carry the characters outside of the US layout. They
# end where the XKB code would pass 255, the largest keycode X11 knows.
EXTRA_KEY_CODES = range(128, 248)

# Pointer buttons by their X11 number -> Linux button code (BTN_LEFT,
# BTN_MIDDLE, BTN_RIGHT, BTN_SIDE, BTN_EXTRA of linux/input-event-codes.h).
BUTTONS = {1: 0x110, 2: 0x112, 3: 0x111, 8: 0x113, 9: 0x114}
# The wheel as X11 buttons -> (wl_pointer axis, direction of one notch).
WHEEL = {4: (0, -1), 5: (0, 1), 6: (1, -1), 7: (1, 1)}


def describe_key(key):
    if len(key) == 1:
        return f"{key!r} (U+{ord(key):04X})"
    return key


def key_of_character(character):
    """The key that sends one character of a text."""
    if character in "\n\r":
        return "Return"
    if character == "\t":
        return "Tab"
    code = ord(character)
    if code < 0x20 or 0x7F <= code <= 0x9F:
        raise ProbeError(f"the control character U+{code:04X} is no key; name the key or use a chord")
    if 0xD800 <= code <= 0xDFFF:
        raise ProbeError("the text on the command line is not valid UTF-8")
    return character


def parse_key(text):
    """A key of the command line: one character or the name of a key."""
    if len(text) == 1:
        return key_of_character(text)
    key = KEY_NAMES.get(text.lower())
    if key is None:
        raise ProbeError(f"unknown key {text!r}; a key is one character or a name such as Return, Escape, F5")
    return key


def parse_modifier(text):
    name = text.strip().lower()
    name = MODIFIER_ALIASES.get(name, name)
    if name not in MODIFIERS:
        raise ProbeError(f"unknown modifier {text!r}; modifiers are {', '.join(MODIFIERS)}")
    return name


def parse_chord(text):
    """`ctrl+shift+v` -> (["ctrl", "shift"], "v"). The key itself may be `+`."""
    if text == "+":
        names, key_text = [], "+"
    elif text.endswith("++"):
        names, key_text = text[:-2].split("+"), "+"
    else:
        *names, key_text = text.split("+")
    if not key_text:
        raise ProbeError(f"the chord {text!r} names no key")
    modifiers = []
    for name in names:
        name = parse_modifier(name)
        if name not in modifiers:
            modifiers.append(name)
    return modifiers, parse_key(key_text)


class Keymap:
    """The keymap of the virtual keyboard, and the way to every key in it.

    The base is the US layout on the key codes of a PC keyboard, so that a
    client sees what a common keyboard would send. A character outside of it
    gets a key of its own with one level, the way wtype does it.
    """

    def __init__(self, extra_characters=()):
        self.keys = []  # (XKB key name, Linux key code, KEYSYM names of its levels)
        self.named = {}  # name of a key without a character -> Linux key code
        self.characters = {}  # character -> (Linux key code, needs Shift)
        for first, names, plain, shifted in US_ROWS:
            for index, name in enumerate(names):
                levels = [PUNCTUATION.get(c, c) for c in (plain[index], shifted[index])]
                self.keys.append((name, first + index, levels))
                self.characters[plain[index]] = (first + index, False)
                self.characters[shifted[index]] = (first + index, True)
        self.keys.append(("SPCE", 57, ["space"]))
        self.characters[" "] = (57, False)
        for key, (_, name, code) in NAMED_KEYS.items():
            # Shift+Tab has a KEYSYM of its own on a PC keyboard (xkb/symbols/pc).
            self.keys.append((name, code, ["Tab", "ISO_Left_Tab"] if key == "Tab" else [key]))
            self.named[key] = code
        extra = [c for c in dict.fromkeys(extra_characters) if c not in self.characters]
        if len(extra) > len(EXTRA_KEY_CODES):
            raise ProbeError(
                f"the script uses {len(extra)} different characters outside of the US layout; "
                f"one keymap has room for {len(EXTRA_KEY_CODES)}"
            )
        for index, character in enumerate(extra):
            code = EXTRA_KEY_CODES[index]
            # `U` and the code point in hex is the XKB name of any character;
            # the files in xkb/symbols use it for Latin-1 and beyond.
            self.keys.append((f"X{index:02X}", code, [f"U{ord(character):04X}"]))
            self.characters[character] = (code, False)

    def lookup(self, key):
        """(Linux key code, needs Shift), or `None` for a key the keymap lacks."""
        if len(key) == 1:
            return self.characters.get(key)
        return self.named[key], False

    def text(self):
        """The keymap in the XKB text format. Types and compatibility are left
        to the compositor, which resolves the two includes and hands its
        clients the complete keymap; the keymap of clipboard-helper.py, which
        ran against labwc, has the same frame."""
        lines = ["xkb_keymap {", 'xkb_keycodes "(unnamed)" {', "minimum = 8;"]
        lines.append(f"maximum = {max(code for _, code, _ in self.keys) + 8};")
        lines += [f"<{name}> = {code + 8};" for name, code, _ in self.keys]
        lines.append("};")
        lines.append('xkb_types "(unnamed)" { include "complete" };')
        lines.append('xkb_compatibility "(unnamed)" { include "complete" };')
        lines.append('xkb_symbols "(unnamed)" {')
        lines += [f"key <{name}> {{ [ {', '.join(levels)} ] }};" for name, _, levels in self.keys]
        # A compositor that derives the modifiers from the keys themselves
        # needs to know which key is which modifier.
        for modifier, name in (("Shift", "LFSH"), ("Control", "LCTL"), ("Mod1", "LALT"), ("Mod4", "LWIN")):
            lines.append(f"modifier_map {modifier} {{ <{name}> }};")
        lines += ["};", "};"]
        return "\n".join(lines) + "\n"


# --------------------------------------------------------------------------
# Scripts
# --------------------------------------------------------------------------


def milliseconds(text):
    value = int(text)
    if value < 0:
        raise argparse.ArgumentTypeError("must not be negative")
    return value


def extent(text):
    match = re.fullmatch(r"(\d+)x(\d+)", text)
    if not match or 0 in (int(match.group(1)), int(match.group(2))):
        raise argparse.ArgumentTypeError("give the size as WIDTHxHEIGHT, for example 1280x720")
    return int(match.group(1)), int(match.group(2))


def modifier_list(text):
    try:
        return list(dict.fromkeys(parse_modifier(word) for word in re.split("[+,]", text)))
    except ProbeError as error:
        raise argparse.ArgumentTypeError(str(error)) from None


# The options of the script commands. argparse reads them in front of the
# script; `script_option` reads the same ones between and after the steps,
# where argparse does not look.
OPTIONS = {
    "--settle-ms": dict(
        type=milliseconds, default=0, metavar="MS", help="wait this long after the script, before the tool ends"
    ),
    "--bind-ms": dict(
        type=milliseconds,
        default=400,
        metavar="MS",
        help="wait this long before the first event, until the clients have bound the new device",
    ),
    "--press-ms": dict(
        type=milliseconds, default=10, metavar="MS", help="time between press and release of a key or a click"
    ),
    "--gap-ms": dict(type=milliseconds, default=10, metavar="MS", help="pause after every key"),
    "--extent": dict(
        type=extent, default=None, metavar="WxH", help="size of the output in pixels, instead of asking wl_output"
    ),
    "--hold": dict(
        type=modifier_list,
        default=[],
        metavar="MODS",
        help="modifiers that stay down during the script, for example shift or ctrl+shift",
    ),
    OVERRIDE: dict(
        action="store_true",
        help="accept a display or socket that does not look like a test server; never :0 or /run/user",
    ),
}


class Words:
    """The words of a script, read from left to right."""

    def __init__(self, words):
        self.words = list(words)
        self.index = 0

    def more(self):
        return self.index < len(self.words)

    def take(self, what):
        if not self.more():
            raise ProbeError(f"the script ends where {what} should follow")
        self.index += 1
        return self.words[self.index - 1]

    def number(self, what, minimum=0):
        word = self.take(what)
        try:
            value = int(word)
        except ValueError:
            raise ProbeError(f"{what} must be a whole number, got {word!r}") from None
        if value < minimum:
            raise ProbeError(f"{what} must be at least {minimum}, got {value}")
        return value


def script_option(args, words, word):
    """Applies an option of the command that stands between the steps."""
    spec = OPTIONS[word]
    name = word[2:].replace("-", "_")
    if spec.get("action") == "store_true":
        setattr(args, name, True)
        return
    text = words.take(f"the value of {word}")
    try:
        setattr(args, name, spec["type"](text))
    except (ValueError, argparse.ArgumentTypeError) as error:
        raise ProbeError(f"bad value {text!r} for {word}: {error}") from None


def parse_pointer_script(args):
    """The steps of a pointer command; options between them go to `args`.

    A step is a list: ["move", x, y, events, milliseconds between them],
    ["press" | "release" | "click", button] or ["wait", milliseconds].
    """
    words = Words(args.script)
    steps = []
    while words.more():
        word = words.take("a step")
        if word == "move":
            text = words.take("X,Y behind move")
            match = re.fullmatch(r"(-?\d+),(-?\d+)", text)
            if not match:
                raise ProbeError(f"move needs X,Y in whole pixels, got {text!r}")
            steps.append(["move", int(match.group(1)), int(match.group(2)), 1, DEFAULT_STEP_MS])
        elif word in ("--steps", "--step-ms"):
            if not steps or steps[-1][0] != "move":
                raise ProbeError(f"{word} belongs behind the move that it splits")
            if word == "--steps":
                steps[-1][3] = words.number("the number behind --steps", 1)
            else:
                steps[-1][4] = words.number("the time behind --step-ms")
        elif word in ("press", "release", "click"):
            button = words.number(f"the button behind {word}", 1)
            if button not in BUTTONS and button not in WHEEL:
                raise ProbeError(f"unknown button {button}; buttons are 1 to 9")
            steps.append([word, button])
        elif word == "wait":
            steps.append(["wait", words.number("the time behind wait")])
        elif word in args.script_options:
            script_option(args, words, word)
        else:
            raise ProbeError(f"unknown step {word!r}; steps are move, press, release, click and wait")
    if not steps:
        raise ProbeError("the script is empty")
    return steps


def parse_key_script(args):
    """The steps of a key command; options between them go to `args`.

    A step is a tuple: ("stroke", modifiers, key), ("type", keys) or
    ("wait", milliseconds).
    """
    words = Words(args.script)
    steps = []
    while words.more():
        word = words.take("a step")
        if word == "chord":
            steps.append(("stroke", *parse_chord(words.take("the keys behind chord"))))
        elif word == "key":
            steps.append(("stroke", [], parse_key(words.take("the key behind key"))))
        elif word == "type":
            steps.append(("type", [key_of_character(c) for c in words.take("the text behind type")]))
        elif word == "wait":
            steps.append(("wait", words.number("the time behind wait")))
        elif word in args.script_options:
            script_option(args, words, word)
        else:
            raise ProbeError(f"unknown step {word!r}; steps are chord, key, type and wait")
    if not steps:
        raise ProbeError("the script is empty")
    return steps


def script_keys(steps):
    """Every key that a key script presses, modifiers included."""
    keys = []
    for step in steps:
        if step[0] == "stroke":
            keys += [MODIFIERS[name][0] for name in step[1]] + [step[2]]
        elif step[0] == "type":
            keys += step[1]
    return keys


class Keys:
    """Chords, keys and text on a keyboard of X11 or Wayland.

    The keyboard offers `lookup(key)`, which returns (code, needs Shift) or
    `None`, `send_key(code, pressed)` and `set_modifiers(mask)`.
    """

    def __init__(self, keyboard, press_ms, gap_ms):
        self.keyboard = keyboard
        self.press_ms = press_ms
        self.gap_ms = gap_ms
        self.held = []  # modifiers that are down, in the order pressed
        self.key_down = None  # code of the key that is down

    def require(self, keys):
        """Fails before the first event if the keyboard lacks one of `keys`:
        half a text typed is worse than none."""
        missing = []
        for key in dict.fromkeys(keys):
            found = self.keyboard.lookup(key)
            if found is None:
                missing.append(key)
            elif found[1] and self.keyboard.lookup("Shift_L") is None and "Shift_L" not in missing:
                missing.append("Shift_L")
        if missing:
            raise ProbeError(
                "the keyboard of the server has no key for " + ", ".join(describe_key(key) for key in missing),
                EXIT_NOT_AVAILABLE,
            )

    def _code(self, key):
        found = self.keyboard.lookup(key)
        if found is None:
            raise ProbeError(f"the keyboard of the server has no key for {describe_key(key)}", EXIT_NOT_AVAILABLE)
        return found

    def _mask(self):
        return sum(MODIFIERS[name][1] for name in self.held)

    def hold(self, name):
        if name in self.held:
            return
        code, _ = self._code(MODIFIERS[name][0])
        # The order of a real keyboard: first the key, then the new state.
        self.keyboard.send_key(code, True)
        self.held.append(name)
        self.keyboard.set_modifiers(self._mask())

    def let_go(self, name):
        if name not in self.held:
            return
        code, _ = self._code(MODIFIERS[name][0])
        self.held.remove(name)
        self.keyboard.send_key(code, False)
        self.keyboard.set_modifiers(self._mask())

    def stroke(self, key, modifiers=()):
        """Presses and releases one key while `modifiers` are down. A key that
        only exists with Shift brings Shift along, as on a real keyboard."""
        wanted = list(modifiers)
        code = None
        if key in MODIFIER_OF_KEY:
            # A modifier key on its own: down and up, with its state.
            if MODIFIER_OF_KEY[key] not in wanted:
                wanted.append(MODIFIER_OF_KEY[key])
        else:
            code, needs_shift = self._code(key)
            if needs_shift and "shift" not in wanted:
                wanted.append("shift")
        added = [name for name in wanted if name not in self.held]
        for name in added:
            self.hold(name)
        if code is not None:
            self.keyboard.send_key(code, True)
            self.key_down = code
        pause(self.press_ms)
        if code is not None:
            self.keyboard.send_key(code, False)
            self.key_down = None
        for name in reversed(added):
            self.let_go(name)
        pause(self.gap_ms)

    def run(self, steps):
        for step in steps:
            if step[0] == "stroke":
                self.stroke(step[2], step[1])
            elif step[0] == "type":
                for key in step[1]:
                    self.stroke(key)
            else:
                pause(step[1])

    def release_all(self):
        if self.key_down is not None:
            code, self.key_down = self.key_down, None
            self.keyboard.send_key(code, False)
        for name in reversed(list(self.held)):
            self.let_go(name)


class Pointer:
    """Pointer steps on a pointer of X11 or Wayland.

    The device offers `position()`, which returns (x, y) or `None` if it
    cannot know, `check_position(x, y)`, `move(x, y)`,
    `button(number, pressed)` and `wheel(number)`.
    """

    def __init__(self, device, press_ms):
        self.device = device
        self.press_ms = press_ms
        self.position = device.position()
        self.down = []  # buttons that are down, in the order pressed

    def check(self, steps):
        """Fails before the first event if the device cannot do a step."""
        known = self.position is not None
        for step in steps:
            if step[0] != "move":
                continue
            if step[3] > 1 and not known:
                raise ProbeError(
                    "move --steps needs an earlier move in the same script: "
                    "a Wayland client cannot ask where the pointer is"
                )
            self.device.check_position(step[1], step[2])
            known = True

    def run(self, steps):
        for step in steps:
            action = step[0]
            if action == "move":
                self._move(*step[1:])
            elif action == "wait":
                pause(step[1])
            elif step[1] in WHEEL:
                # A wheel has no pressed state: one notch per press or click.
                if action != "release":
                    self.device.wheel(step[1])
            else:
                if action in ("press", "click"):
                    self.device.button(step[1], True)
                    self.down.append(step[1])
                if action == "click":
                    pause(self.press_ms)
                if action in ("release", "click"):
                    self.device.button(step[1], False)
                    if step[1] in self.down:
                        self.down.remove(step[1])

    def _move(self, x, y, events, step_ms):
        if events > 1:
            start_x, start_y = self.position
            for index in range(1, events):
                self.device.move(
                    start_x + round((x - start_x) * index / events),
                    start_y + round((y - start_y) * index / events),
                )
                pause(step_ms)
        self.device.move(x, y)
        self.position = (x, y)

    def release_all(self):
        while self.down:
            self.device.button(self.down.pop(), False)


def perform(action, pointer=None, keys=None, hold=()):
    """Runs `action` with the modifiers `hold` down. If anything fails, a
    signal included, nothing that this call pressed stays pressed: a stuck
    button or key would spoil every later test on the same server."""
    try:
        for name in hold:
            keys.hold(name)
        action()
        for name in reversed(hold):
            keys.let_go(name)
    except BaseException:
        for device in (pointer, keys):
            try:
                if device is not None:
                    device.release_all()
            except (ProbeError, OSError):
                pass  # the first failure is the one to report
        raise


# --------------------------------------------------------------------------
# Wayland
# --------------------------------------------------------------------------


def wl_uint(value):
    return struct.pack("=I", value)


def wl_int(value):
    return struct.pack("=i", value)


def wl_fixed(value):
    """A signed number with 8 bits behind the point."""
    return struct.pack("=i", round(value * 256))


def wl_string(text):
    data = text.encode() + b"\0"
    return struct.pack("=I", len(data)) + data + b"\0" * pad4(len(data))


class WlReader:
    """Decodes the arguments of one Wayland event."""

    def __init__(self, payload):
        self.payload = payload
        self.offset = 0

    def uint(self):
        (value,) = struct.unpack_from("=I", self.payload, self.offset)
        self.offset += 4
        return value

    def int(self):
        (value,) = struct.unpack_from("=i", self.payload, self.offset)
        self.offset += 4
        return value

    def string(self):
        length = self.uint()
        data = self.payload[self.offset : self.offset + length - 1]
        self.offset += length + pad4(length)
        return data.decode()


class Wayland:
    """A minimal Wayland client: registry, requests, events."""

    DISPLAY = 1

    def __init__(self, override):
        path = checked_wayland_socket(override)
        self.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        try:
            self.sock.connect(path)
        except OSError as error:
            raise ProbeError(f"cannot connect to the compositor at {path}: {error}") from None
        self.buffer = bytearray()
        self.handlers = {self.DISPLAY: self._display_event}
        self.last_id = self.DISPLAY
        self.globals = {}
        self.registry = self.new_id(self._registry_event)
        self.request(self.DISPLAY, 1, wl_uint(self.registry))  # get_registry
        self.roundtrip()

    def new_id(self, handler=None):
        self.last_id += 1
        self.handlers[self.last_id] = handler
        return self.last_id

    def request(self, obj, opcode, payload=b"", fds=()):
        message = struct.pack("=II", obj, ((8 + len(payload)) << 16) | opcode) + payload
        if fds:
            socket.send_fds(self.sock, [message], list(fds))
        else:
            self.sock.sendall(message)

    def bind(self, interface, max_version, handler=None):
        if interface not in self.globals:
            raise ProbeError(f"the compositor does not offer {interface}", EXIT_NOT_AVAILABLE)
        name, version = self.globals[interface]
        version = min(version, max_version)
        obj = self.new_id(handler)
        # wl_registry.bind(name, interface, version, new_id)
        payload = wl_uint(name) + wl_string(interface) + wl_uint(version) + wl_uint(obj)
        self.request(self.registry, 0, payload)
        return obj, version

    def dispatch(self, timeout):
        """Waits up to `timeout` seconds for data and handles complete events."""
        if not select.select([self.sock], [], [], timeout)[0]:
            return False
        data, fds, _flags, _address = socket.recv_fds(self.sock, 65536, 16)
        for fd in fds:
            os.close(fd)  # no event that this tool listens to carries one
        if not data:
            raise ProbeError("the compositor closed the connection")
        self.buffer += data
        while len(self.buffer) >= 8:
            obj, word = struct.unpack_from("=II", self.buffer)
            size, opcode = word >> 16, word & 0xFFFF
            if size < 8:
                raise ProbeError("the compositor sent a message without a header")
            if len(self.buffer) < size:
                break
            payload = bytes(self.buffer[8:size])
            del self.buffer[:size]
            handler = self.handlers.get(obj)
            if handler:
                handler(opcode, payload)
        return True

    def roundtrip(self):
        """Returns when the compositor has handled every request sent so far."""
        done = []
        callback = self.new_id(lambda opcode, payload: done.append(True))
        self.request(self.DISPLAY, 0, wl_uint(callback))  # sync
        deadline = time.monotonic() + SERVER_TIMEOUT
        while not done:
            if time.monotonic() > deadline:
                raise ProbeError("the compositor does not answer", EXIT_TIMEOUT)
            self.dispatch(0.5)

    def _display_event(self, opcode, payload):
        reader = WlReader(payload)
        if opcode == 0:  # error
            obj, code = reader.uint(), reader.uint()
            raise ProbeError(f"Wayland protocol error on object {obj}, code {code}: {reader.string()}")
        if opcode == 1:  # delete_id
            self.handlers.pop(reader.uint(), None)

    def _registry_event(self, opcode, payload):
        if opcode == 0:  # global
            reader = WlReader(payload)
            name, interface, version = reader.uint(), reader.string(), reader.uint()
            # The first one announced wins: with several outputs the pointer
            # is mapped to the first.
            self.globals.setdefault(interface, (name, version))


class WlKeyboard:
    """A virtual keyboard with a keymap of its own (zwp_virtual_keyboard_v1).

    wlroots does not derive the modifier state of a virtual keyboard from its
    keys: without the `modifiers` request Ctrl+Shift+V arrives as a plain v.
    """

    def __init__(self, wayland, seat, extra_characters=()):
        self.wayland = wayland
        self.keymap = Keymap(extra_characters)
        manager, _ = wayland.bind("zwp_virtual_keyboard_manager_v1", 1)
        self.keyboard = wayland.new_id()
        wayland.request(manager, 0, wl_uint(seat) + wl_uint(self.keyboard))  # create_virtual_keyboard
        text = self.keymap.text().encode() + b"\0"
        fd = os.memfd_create("mimir-input-keymap")
        try:
            rest = memoryview(text)
            while rest:
                rest = rest[os.write(fd, rest) :]
            # keymap(format, fd, size); format 1 is xkb_v1. The descriptor
            # travels next to the message, not in it.
            wayland.request(self.keyboard, 0, wl_uint(1) + wl_uint(len(text)), fds=[fd])
        finally:
            os.close(fd)
        wayland.roundtrip()

    def lookup(self, key):
        return self.keymap.lookup(key)

    def send_key(self, code, pressed):
        payload = wl_uint(timestamp()) + wl_uint(code) + wl_uint(1 if pressed else 0)
        self.wayland.request(self.keyboard, 1, payload)  # key(time, key, state)
        self.wayland.roundtrip()

    def set_modifiers(self, mask):
        # modifiers(depressed, latched, locked, group)
        self.wayland.request(self.keyboard, 2, wl_uint(mask) + wl_uint(0) + wl_uint(0) + wl_uint(0))
        self.wayland.roundtrip()

    def destroy(self):
        self.wayland.request(self.keyboard, 3)  # destroy


class WlPointer:
    """A virtual pointer (zwlr_virtual_pointer_v1), mapped to the first output."""

    def __init__(self, wayland, seat, size):
        self.wayland = wayland
        manager, version = wayland.bind("zwlr_virtual_pointer_manager_v1", 2)
        output = None
        state = {"mode": None, "scale": 1}

        def output_event(opcode, payload):
            reader = WlReader(payload)
            if opcode == 1:  # mode(flags, width, height, refresh)
                flags, width, height = reader.uint(), reader.int(), reader.int()
                if flags & 1:  # current
                    state["mode"] = (width, height)
            elif opcode == 3:  # scale(factor)
                state["scale"] = reader.int()

        if "wl_output" in wayland.globals:
            output, _ = wayland.bind("wl_output", 2, output_event)
            wayland.roundtrip()  # the output describes itself right after the bind
        if size is None:
            if state["mode"] is None:
                raise ProbeError("the compositor names no output mode; give --extent WxH", EXIT_NOT_AVAILABLE)
            # Positions are in the pixels that clients see, not in those of
            # the mode. A rotated output is not handled.
            scale = max(1, state["scale"])
            size = (state["mode"][0] // scale, state["mode"][1] // scale)
        self.size = size
        self.pointer = wayland.new_id()
        if version >= 2 and output is not None:
            # create_virtual_pointer_with_output(seat, output, id)
            wayland.request(manager, 2, wl_uint(seat) + wl_uint(output) + wl_uint(self.pointer))
        else:
            wayland.request(manager, 0, wl_uint(seat) + wl_uint(self.pointer))  # create_virtual_pointer
        wayland.roundtrip()

    def position(self):
        return None  # the protocol has no way to ask

    def check_position(self, x, y):
        pass  # `move` keeps every position on the output

    def _frame(self):
        self.wayland.request(self.pointer, 4)  # frame: the events so far belong together
        self.wayland.roundtrip()

    def move(self, x, y):
        # The request has no negative positions, and the compositor keeps
        # the pointer on the output anyway.
        width, height = self.size
        x, y = min(max(x, 0), width - 1), min(max(y, 0), height - 1)
        # motion_absolute(time, x, y, x_extent, y_extent). The compositor
        # computes x / x_extent * width in floating point, which can end a
        # hair below the pixel that was meant, and on the edge of a window
        # that is outside of it. 1/256 of a pixel more, the smallest step a
        # client is told, keeps the position inside the pixel.
        payload = wl_uint(timestamp()) + wl_uint(x * 256 + 1) + wl_uint(y * 256 + 1)
        payload += wl_uint(width * 256) + wl_uint(height * 256)
        self.wayland.request(self.pointer, 1, payload)
        self._frame()

    def button(self, number, pressed):
        payload = wl_uint(timestamp()) + wl_uint(BUTTONS[number]) + wl_uint(1 if pressed else 0)
        self.wayland.request(self.pointer, 2, payload)  # button(time, button, state)
        self._frame()

    def wheel(self, number):
        axis, direction = WHEEL[number]
        self.wayland.request(self.pointer, 5, wl_uint(0))  # axis_source(wheel)
        # axis_discrete(time, axis, value, steps): one notch of a mouse wheel
        # is the value 15 and one step, which is what libinput reports.
        payload = wl_uint(timestamp()) + wl_uint(axis) + wl_fixed(15 * direction) + wl_int(direction)
        self.wayland.request(self.pointer, 7, payload)
        self._frame()

    def destroy(self):
        self.wayland.request(self.pointer, 8)  # destroy


def cmd_wl_pointer(args):
    steps = parse_pointer_script(args)
    wayland = Wayland(args.i_know_this_is_a_test_server)
    seat, _ = wayland.bind("wl_seat", 1)
    device = WlPointer(wayland, seat, args.extent)
    pointer = Pointer(device, args.press_ms)
    pointer.check(steps)
    keyboard = WlKeyboard(wayland, seat) if args.hold else None
    keys = Keys(keyboard, args.press_ms, 0) if keyboard else None
    # Clients bind wl_pointer and wl_keyboard only after they see the new
    # seat capability; what is sent before that is lost for them.
    pause(args.bind_ms)
    perform(lambda: pointer.run(steps), pointer, keys, args.hold)
    # A virtual pointer cannot keep a button down beyond its own life: the
    # compositor would hold it for ever.
    left = list(pointer.down)
    pointer.release_all()
    wayland.roundtrip()
    pause(args.settle_ms)
    # Only now: a device that goes away early can take its events with it.
    for one in (keyboard, device):
        if one is not None:
            one.destroy()
    wayland.roundtrip()
    if left:
        raise ProbeError(
            f"the script ends with button {', '.join(map(str, left))} down; released, "
            "because a virtual pointer ends with the call that made it"
        )
    return EXIT_OK


def cmd_wl_key(args):
    steps = parse_key_script(args)
    wayland = Wayland(args.i_know_this_is_a_test_server)
    seat, _ = wayland.bind("wl_seat", 1)
    keyboard = WlKeyboard(wayland, seat, [key for key in script_keys(steps) if len(key) == 1])
    keys = Keys(keyboard, args.press_ms, args.gap_ms)
    keys.require(script_keys(steps))
    # Clients bind wl_keyboard only after they see the new seat capability.
    pause(args.bind_ms)
    perform(lambda: keys.run(steps), keys=keys)
    wayland.roundtrip()
    pause(args.settle_ms)
    # Only now: a device that goes away early can take its events with it.
    keyboard.destroy()
    wayland.roundtrip()
    return EXIT_OK


# --------------------------------------------------------------------------
# X11
# --------------------------------------------------------------------------

X_ERRORS = {
    1: "BadRequest",
    2: "BadValue",
    3: "BadWindow",
    5: "BadAtom",
    8: "BadMatch",
    9: "BadDrawable",
    10: "BadAccess",
    11: "BadAlloc",
    16: "BadLength",
    17: "BadImplementation",
}
X_WM_NAME = 39  # predefined atoms
X_WM_CLASS = 67
X_VIEWABLE = 2  # map-state of GetWindowAttributes
# Shift, Lock, Control, Mod1 (Alt) and Mod4 (Super) in the mask of QueryPointer.
X_MODIFIER_MASK = 0x4F


class X11:
    """A minimal X11 client over the local socket: requests and replies."""

    def __init__(self, override):
        number = checked_x_display(override)
        self.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        try:
            self.sock.connect(f"/tmp/.X11-unix/X{number}")
        except OSError as error:
            raise ProbeError(f"cannot connect to the X display :{number}: {error}") from None
        # Little-endian, protocol 11.0, no authorization: a test server
        # started without -auth accepts every local client.
        self.sock.sendall(struct.pack("<BxHHHHxx", 0x6C, 11, 0, 0, 0))
        status, reason_length, _, _, length = struct.unpack("<BBHHH", self._receive(8))
        body = self._receive(length * 4)
        if status != 1:
            reason = body[:reason_length].decode(errors="replace") if status == 0 else "it wants authorization"
            raise ProbeError(f"the X server refused the connection: {reason}")
        (_, _, _, _, vendor_length, _, roots, formats, _, _, _, _, self.min_keycode, self.max_keycode) = (
            struct.unpack_from("<IIIIHHBBBBBBBB", body)
        )
        if roots < 1:
            raise ProbeError("the X server has no screen")
        offset = 32 + vendor_length + pad4(vendor_length) + 8 * formats
        (self.root,) = struct.unpack_from("<I", body, offset)
        self.width, self.height = struct.unpack_from("<HH", body, offset + 20)
        self.sequence = 0

    def _receive(self, length):
        """Reads exactly `length` bytes, or gives up after SERVER_TIMEOUT."""
        deadline = time.monotonic() + SERVER_TIMEOUT
        data = bytearray()
        while len(data) < length:
            if not select.select([self.sock], [], [], max(0.0, deadline - time.monotonic()))[0]:
                raise ProbeError("the X server does not answer", EXIT_TIMEOUT)
            chunk = self.sock.recv(length - len(data))
            if not chunk:
                raise ProbeError("the X server closed the connection")
            data += chunk
        return bytes(data)

    def _request(self, opcode, detail, body=b""):
        body += b"\0" * pad4(len(body))
        self.sock.sendall(struct.pack("<BBH", opcode, detail, 1 + len(body) // 4) + body)
        self.sequence = (self.sequence + 1) & 0xFFFF

    def _reply(self, tolerate_error=False):
        """The reply to the request sent last.

        XTestFakeInput has no reply, so its error arrives here, in front of
        the reply to the request behind it, and ends the run. An error of
        the last request itself returns `None` with `tolerate_error`, for
        windows that go away while they are looked at.
        """
        while True:
            packet = self._receive(32)
            (sequence,) = struct.unpack_from("<H", packet, 2)
            if packet[0] == 1:
                (extra,) = struct.unpack_from("<I", packet, 4)
                if extra:
                    packet += self._receive(extra * 4)
                if sequence == self.sequence:
                    return packet
                # Else: the reply that was still on its way when an error
                # ended the run and the releasing began.
            elif packet[0] == 0:
                if tolerate_error and sequence == self.sequence:
                    return None
                value, minor, major = struct.unpack_from("<IHB", packet, 4)
                name = X_ERRORS.get(packet[1], "error")
                raise ProbeError(f"X error {packet[1]} ({name}) for request {major}.{minor}, value {value:#x}")
            # Anything else is an event. This tool selects none, and those
            # that come unasked (MappingNotify) are 32 bytes as well.

    def sync(self):
        """Returns when the server has executed every request sent so far."""
        self._request(43, 0)  # GetInputFocus
        self._reply()

    def extension(self, name):
        """The major opcode of an extension, or `None`."""
        data = name.encode()
        self._request(98, 0, struct.pack("<Hxx", len(data)) + data)  # QueryExtension
        reply = self._reply()
        return reply[9] if reply[8] else None

    def atom(self, name, only_if_exists=False):
        data = name.encode()
        self._request(16, 1 if only_if_exists else 0, struct.pack("<Hxx", len(data)) + data)  # InternAtom
        return struct.unpack_from("<I", self._reply(), 8)[0]

    def query_pointer(self):
        """(x, y) on the root window and the mask of modifiers and buttons."""
        self._request(38, 0, struct.pack("<I", self.root))  # QueryPointer
        x, y, _, _, mask = struct.unpack_from("<hhhhH", self._reply(), 16)
        return x, y, mask

    def keyboard_mapping(self):
        """(KEYSYMs per keycode, the KEYSYMs of all keycodes from min_keycode on)."""
        count = self.max_keycode - self.min_keycode + 1
        self._request(101, 0, struct.pack("<BBxx", self.min_keycode, count))  # GetKeyboardMapping
        reply = self._reply()
        per_key = reply[1]
        return per_key, struct.unpack_from(f"<{per_key * count}I", reply, 32)

    def children(self, window):
        """The child windows from bottom to top; none if the window is gone."""
        self._request(15, 0, struct.pack("<I", window))  # QueryTree
        reply = self._reply(tolerate_error=True)
        if reply is None:
            return []
        (count,) = struct.unpack_from("<H", reply, 16)
        return list(struct.unpack_from(f"<{count}I", reply, 32))

    def map_state(self, window):
        self._request(3, 0, struct.pack("<I", window))  # GetWindowAttributes
        reply = self._reply(tolerate_error=True)
        return None if reply is None else reply[26]

    def geometry(self, window):
        """(width, height, border width) of a window."""
        self._request(14, 0, struct.pack("<I", window))  # GetGeometry
        reply = self._reply(tolerate_error=True)
        if reply is None:
            return None
        _, _, width, height, border = struct.unpack_from("<hhHHH", reply, 12)
        return width, height, border

    def root_position(self, window):
        """Where the origin of a window lies on the root window."""
        self._request(40, 0, struct.pack("<IIhh", window, self.root, 0, 0))  # TranslateCoordinates
        reply = self._reply(tolerate_error=True)
        return None if reply is None else struct.unpack_from("<hh", reply, 12)

    def get_property(self, window, prop):
        """The value of a property as bytes; `None` if there is none."""
        # GetProperty: any type, from the start, at most 4096 bytes.
        self._request(20, 0, struct.pack("<IIIII", window, prop, 0, 0, 1024))
        reply = self._reply(tolerate_error=True)
        if reply is None:
            return None
        kind, _, units = struct.unpack_from("<III", reply, 8)
        if kind == 0:
            return None
        return reply[32 : 32 + units * (reply[1] // 8)]


class XTest:
    """Synthetic input through the XTEST extension."""

    def __init__(self, x):
        self.x = x
        self.opcode = x.extension("XTEST")
        if self.opcode is None:
            raise ProbeError("the X server has no XTEST extension", EXIT_NOT_AVAILABLE)
        # XTestGetVersion, as a check that the opcode answers as XTEST 2.x.
        x._request(self.opcode, 0, struct.pack("<BxH", 2, 2))
        if x._reply()[1] != 2:
            raise ProbeError("the X server speaks another XTEST than version 2", EXIT_NOT_AVAILABLE)

    def fake(self, kind, detail, x=0, y=0):
        """XTestFakeInput with one event, then a round trip: when this returns
        the server has put the event on its way, and an error has shown."""
        # type, detail, 2 unused, delay (0: none), root for a motion, 8
        # unused, x and y for a motion, 8 unused.
        root = self.x.root if kind == 6 else 0
        body = struct.pack("<BBHIIIIhhIHBB", kind, detail, 0, 0, root, 0, 0, x, y, 0, 0, 0, 0)
        self.x._request(self.opcode, 2, body)
        self.x.sync()


def keysym_character(keysym):
    """The character of a KEYSYM (appendix A of the X protocol), if it has one."""
    if 0x20 <= keysym <= 0x7E or 0xA0 <= keysym <= 0xFF:
        return chr(keysym)
    if 0x01000100 <= keysym <= 0x0110FFFF:
        return chr(keysym - 0x01000000)
    return None


def character_keysyms(character):
    """The KEYSYMs that a keyboard mapping may use for a character."""
    code = ord(character)
    if 0x20 <= code <= 0x7E or 0xA0 <= code <= 0xFF:
        return [code]  # Latin-1: the KEYSYM is the code point
    keysyms = [0x01000000 + code]  # Unicode KEYSYM
    if character == "\u20ac":
        keysyms.append(0x20AC)  # EuroSign, the one older KEYSYM that layouts still use widely
    return keysyms


def group_one(keysyms):
    """The KEYSYMs of a key without and with Shift, by the rules for group 1
    in chapter 5 of the X protocol: a single alphabetic KEYSYM stands for its
    lowercase and its uppercase form, any other single KEYSYM for itself."""
    keysyms = list(keysyms)
    while keysyms and keysyms[-1] == 0:
        keysyms.pop()
    plain = keysyms[0] if keysyms else 0
    shifted = keysyms[1] if len(keysyms) > 1 else 0
    if plain and not shifted:
        character = keysym_character(plain)
        if character:
            lower, upper = character.lower(), character.upper()
            if lower != upper and len(lower) == 1 and len(upper) == 1:
                return character_keysyms(lower)[0], character_keysyms(upper)[0]
    return plain, shifted


class XKeyboard:
    """Keys through XTEST, found in the keyboard mapping of the server."""

    def __init__(self, x, xtest):
        self.xtest = xtest
        self.table = {}  # KEYSYM -> (keycode, needs Shift)
        per_key, keysyms = x.keyboard_mapping()
        if per_key == 0:
            raise ProbeError("the X server has an empty keyboard mapping", EXIT_NOT_AVAILABLE)
        levels = []
        for index in range(len(keysyms) // per_key):
            plain, shifted = group_one(keysyms[index * per_key : (index + 1) * per_key])
            levels.append((x.min_keycode + index, plain, shifted))
        # A place without Shift wins over one with Shift, wherever it is.
        for keycode, plain, _ in levels:
            if plain:
                self.table.setdefault(plain, (keycode, False))
        for keycode, _, shifted in levels:
            if shifted:
                self.table.setdefault(shifted, (keycode, True))

    def lookup(self, key):
        """(keycode, needs Shift), or `None` for a key the mapping lacks."""
        keysyms = character_keysyms(key) if len(key) == 1 else [NAMED_KEYS[key][0]]
        for keysym in keysyms:
            if keysym in self.table:
                return self.table[keysym]
        return None

    def send_key(self, code, pressed):
        self.xtest.fake(2 if pressed else 3, code)  # KeyPress, KeyRelease

    def set_modifiers(self, mask):
        pass  # the X server follows the modifier keys itself


class XPointer:
    """The pointer through XTEST."""

    def __init__(self, x, xtest):
        self.x = x
        self.xtest = xtest

    def position(self):
        x, y, _ = self.x.query_pointer()
        return x, y

    def check_position(self, x, y):
        if not (-32768 <= x <= 32767 and -32768 <= y <= 32767):
            raise ProbeError(f"the position {x},{y} does not fit into the 16 bits of the X protocol")

    def move(self, x, y):
        # MotionNotify with detail 0: an absolute position on the root
        # window. The server moves a position off the screen to its edge.
        self.xtest.fake(6, 0, x, y)

    def button(self, number, pressed):
        self.xtest.fake(4 if pressed else 5, number)  # ButtonPress, ButtonRelease

    def wheel(self, number):
        # The wheel of X11 is a button that goes down and up at once.
        self.button(number, True)
        self.button(number, False)


def cmd_x_pointer(args):
    steps = parse_pointer_script(args)
    x = X11(args.i_know_this_is_a_test_server)
    xtest = XTest(x)
    pointer = Pointer(XPointer(x, xtest), args.press_ms)
    pointer.check(steps)
    keys = None
    if args.hold:
        keys = Keys(XKeyboard(x, xtest), args.press_ms, 0)
        keys.require(MODIFIERS[name][0] for name in args.hold)
    # A button that the script leaves down stays down in the server: XTEST
    # state outlives the client, and a later call can release it.
    perform(lambda: pointer.run(steps), pointer, keys, args.hold)
    x.sync()
    pause(args.settle_ms)
    return EXIT_OK


def cmd_x_key(args):
    steps = parse_key_script(args)
    x = X11(args.i_know_this_is_a_test_server)
    keys = Keys(XKeyboard(x, XTest(x)), args.press_ms, args.gap_ms)
    keys.require(script_keys(steps))
    _, _, mask = x.query_pointer()
    if mask & X_MODIFIER_MASK:
        raise ProbeError(
            f"a modifier is already down or locked in the X server (mask {mask & X_MODIFIER_MASK:#x}): "
            "the keys would arrive as other keys"
        )
    perform(lambda: keys.run(steps), keys=keys)
    x.sync()
    pause(args.settle_ms)
    return EXIT_OK


def window_text(value):
    """A property as text: UTF-8 if it is that, Latin-1 (STRING) otherwise."""
    try:
        return value.decode("utf-8")
    except UnicodeDecodeError:
        return value.decode("latin-1")


def describe_window(x, window, name_atom):
    """Class and title of a window; `None` if it is gone or not on the screen."""
    if x.map_state(window) != X_VIEWABLE:
        return None
    wm_class = x.get_property(window, X_WM_CLASS) or b""  # instance NUL class NUL
    title = x.get_property(window, name_atom) if name_atom else None  # _NET_WM_NAME, UTF-8
    title = title or x.get_property(window, X_WM_NAME) or b""
    return {
        "window": window,
        "class": [window_text(part) for part in wm_class.split(b"\0") if part],
        "name": window_text(title).rstrip("\0"),
    }


def find_windows(x, wanted, name_atom):
    """The viewable client windows with `wanted` in class or title, from
    bottom to top."""
    wanted = wanted.casefold()
    found = []
    for top in x.children(x.root):
        level = [top]
        # Without a window manager a client window is a child of the root;
        # with one it sits inside one or two frames without a name.
        for _ in range(3):
            below = []
            for window in level:
                info = describe_window(x, window, name_atom)
                if info is None:
                    continue
                texts = info["class"] + [info["name"]]
                if not any(texts):
                    below += x.children(window)
                elif any(wanted in text.casefold() for text in texts):
                    found.append(info)
            level = below
    return found


def cmd_x_window(args):
    x = X11(args.i_know_this_is_a_test_server)
    deadline = time.monotonic() + args.wait_ms / 1000
    while True:
        # The atom exists only once a client has used it, so ask every time.
        found = find_windows(x, args.match, x.atom("_NET_WM_NAME", only_if_exists=True))
        if found or time.monotonic() >= deadline:
            break
        time.sleep(0.1)
    if not found:
        note(f"no viewable window has {args.match!r} in its class or title")
        return EXIT_NOT_AVAILABLE
    info = found[-1]  # the one on top
    geometry = x.geometry(info["window"])
    origin = x.root_position(info["window"])
    if geometry is None or origin is None:
        raise ProbeError("the window went away while it was measured", EXIT_NOT_AVAILABLE)
    # x and y are where the content of the window starts on the screen, the
    # same coordinates that x-pointer takes.
    info.update(x=origin[0], y=origin[1], width=geometry[0], height=geometry[1], border=geometry[2])
    info.update(matches=len(found), screen={"width": x.width, "height": x.height})
    print(json.dumps(info))
    return EXIT_OK


# --------------------------------------------------------------------------
# Command line
# --------------------------------------------------------------------------


def stopped(signum, _frame):
    """Turns a signal into a failure, so that `perform` releases what is down."""
    raise ProbeError(f"stopped by signal {signum}", EXIT_TIMEOUT)


def main():
    parser = argparse.ArgumentParser(
        description=__doc__.split("\n")[0],
        epilog=__doc__.split("\n", 2)[2],
        formatter_class=argparse.RawDescriptionHelpFormatter,
    )
    commands = parser.add_subparsers(dest="command", required=True)

    def add_script_command(name, run, summary, options):
        command = commands.add_parser(name, help=summary, description=summary + "; the steps are in the main help")
        for option in options:
            command.add_argument(option, **OPTIONS[option])
        command.add_argument("script", nargs=argparse.REMAINDER, metavar="STEP", help="the steps, in order")
        command.set_defaults(run=run, script_options=options)

    add_script_command(
        "x-pointer", cmd_x_pointer, "pointer steps through XTEST", ["--settle-ms", "--press-ms", "--hold", OVERRIDE]
    )
    add_script_command(
        "x-key",
        cmd_x_key,
        "chords, keys and text through XTEST",
        ["--settle-ms", "--press-ms", "--gap-ms", OVERRIDE],
    )
    add_script_command(
        "wl-pointer",
        cmd_wl_pointer,
        "pointer steps through a virtual pointer",
        ["--settle-ms", "--bind-ms", "--press-ms", "--hold", "--extent", OVERRIDE],
    )
    add_script_command(
        "wl-key",
        cmd_wl_key,
        "chords, keys and text through a virtual keyboard",
        ["--settle-ms", "--bind-ms", "--press-ms", "--gap-ms", OVERRIDE],
    )

    command = commands.add_parser("x-window", help="position and size of a top-level window, as JSON")
    command.add_argument("match", help="part of the WM_CLASS or of the title, case ignored")
    command.add_argument("--wait-ms", type=milliseconds, default=0, help="poll this long for the window")
    command.add_argument(OVERRIDE, **OPTIONS[OVERRIDE])
    command.set_defaults(run=cmd_x_window)

    args = parser.parse_args()
    signal.signal(signal.SIGTERM, stopped)
    signal.signal(signal.SIGINT, stopped)
    try:
        return args.run(args)
    except ProbeError as error:
        note(str(error))
        return error.status
    except (OSError, struct.error) as error:
        # The server went away or answered with less than its protocol says.
        note(f"{type(error).__name__}: {error}")
        return EXIT_ERROR


if __name__ == "__main__":
    sys.exit(main())
