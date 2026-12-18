#!/usr/bin/env python3
"""Independent clipboard clients for the headless clipboard probe (probe 4).

The development machine has no wl-copy, wl-paste, wtype or xclip, and the
probe may not install packages. This file therefore speaks just enough of the
Wayland and X11 wire protocols to stand in for them, using only the Python
standard library. It shares no code with GPUI, so a transfer between it and
`probe/src/bin/clipboard.rs` checks GPUI against a second implementation.

Commands:
  wl-copy   own the clipboard or primary selection (wlr/ext data-control)
  wl-paste  read a selection, or list the MIME types it offers
  wl-key    press a key through a virtual keyboard, so that the focused
            client receives an input serial
  x-copy    own an X11 selection and serve it, optionally via INCR
  x-paste   read an X11 selection, or list its targets
  make-png  write a deterministic PNG of a given size

It only talks to private test servers: a Wayland socket below /run/user and
the X display :0 are refused.

Exit status: 0 done, 2 usage or protocol error, 3 content not available,
5 timed out.
"""

import argparse
import collections
import os
import random
import select
import socket
import struct
import sys
import threading
import time
import zlib

EXIT_OK = 0
EXIT_ERROR = 2
EXIT_NOT_AVAILABLE = 3
EXIT_TIMEOUT = 5


class ProbeError(Exception):
    def __init__(self, message, status=EXIT_ERROR):
        super().__init__(message)
        self.status = status


def note(message):
    print(f"clipboard-helper: {message}", file=sys.stderr, flush=True)


def write_status(path, line):
    """Writes `line` so that a watching script never sees a partial file."""
    if not path:
        return
    temporary = path + ".tmp"
    with open(temporary, "w", encoding="utf-8") as handle:
        handle.write(line + "\n")
    os.rename(temporary, path)


def serve_until(stop_file, hold_ms, step, finished=lambda: False):
    """Calls `step` until the stop file appears, the time is up or `finished`."""
    deadline = time.monotonic() + hold_ms / 1000
    while time.monotonic() < deadline and not finished():
        if stop_file and os.path.exists(stop_file):
            return
        step()


def pad4(length):
    return (4 - length % 4) % 4


# --------------------------------------------------------------------------
# Wayland
# --------------------------------------------------------------------------


def wl_uint(value):
    return struct.pack("=I", value)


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

    def string(self):
        length = self.uint()
        data = self.payload[self.offset : self.offset + length - 1]
        self.offset += length + pad4(length)
        return data.decode()


def wayland_socket_path():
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
    if os.path.realpath(path).startswith("/run/user/"):
        raise ProbeError(f"refusing to use a session compositor: {path}")
    return path


class Wayland:
    """A minimal Wayland client: registry, requests, events, file descriptors."""

    DISPLAY = 1

    def __init__(self):
        self.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.sock.connect(wayland_socket_path())
        self.buffer = bytearray()
        self.fds = collections.deque()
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

    def bind(self, interface, max_version):
        if interface not in self.globals:
            raise ProbeError(f"the compositor does not offer {interface}")
        name, version = self.globals[interface]
        version = min(version, max_version)
        obj = self.new_id()
        # wl_registry.bind(name, interface, version, new_id)
        payload = wl_uint(name) + wl_string(interface) + wl_uint(version) + wl_uint(obj)
        self.request(self.registry, 0, payload)
        return obj, version

    def dispatch(self, timeout):
        """Waits up to `timeout` seconds for data and handles complete events."""
        if not select.select([self.sock], [], [], timeout)[0]:
            return False
        data, fds, _flags, _address = socket.recv_fds(self.sock, 65536, 16)
        if not data:
            raise ProbeError("the compositor closed the connection")
        self.buffer += data
        self.fds.extend(fds)
        while len(self.buffer) >= 8:
            obj, word = struct.unpack_from("=II", self.buffer)
            size, opcode = word >> 16, word & 0xFFFF
            if len(self.buffer) < size:
                break
            payload = bytes(self.buffer[8:size])
            del self.buffer[:size]
            handler = self.handlers.get(obj)
            if handler:
                handler(opcode, payload)
        return True

    def roundtrip(self):
        done = []
        callback = self.new_id(lambda opcode, payload: done.append(True))
        self.request(self.DISPLAY, 0, wl_uint(callback))  # sync
        deadline = time.monotonic() + 10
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
            self.globals[interface] = (name, version)


def bind_data_control(wayland, selection):
    """Returns (manager, seat). wlr and ext data-control share their opcodes."""
    seat, _ = wayland.bind("wl_seat", 1)
    if "zwlr_data_control_manager_v1" in wayland.globals:
        manager, version = wayland.bind("zwlr_data_control_manager_v1", 2)
        if selection == "primary" and version < 2:
            raise ProbeError("this data-control version has no primary selection")
    else:
        manager, _ = wayland.bind("ext_data_control_manager_v1", 1)
    return manager, seat


def send_to_fd(fd, data, stall):
    """Writes a selection to the pipe of the requesting client."""
    if stall:
        return  # keep the pipe open and silent: the reader has to time out
    try:
        with os.fdopen(fd, "wb", closefd=True) as pipe:
            pipe.write(data)
    except OSError as error:
        note(f"the reader went away: {error}")


def cmd_wl_copy(args):
    contents = read_contents(args)
    wayland = Wayland()
    manager, seat = bind_data_control(wayland, args.selection)
    state = {"cancelled": False, "requests": 0}
    stalled = []

    def source_event(opcode, payload):
        if opcode == 0:  # send(mime_type, fd)
            mime_type = WlReader(payload).string()
            fd = wayland.fds.popleft()
            state["requests"] += 1
            if args.stall:
                stalled.append(fd)
                return
            data = contents.get(mime_type, b"")
            threading.Thread(target=send_to_fd, args=(fd, data, False), daemon=True).start()
        elif opcode == 1:  # cancelled
            state["cancelled"] = True

    source = wayland.new_id(source_event)
    wayland.request(manager, 0, wl_uint(source))  # create_data_source
    for mime_type in contents:
        wayland.request(source, 0, wl_string(mime_type))  # offer
    device = wayland.new_id()
    wayland.request(manager, 1, wl_uint(device) + wl_uint(seat))  # get_data_device
    opcode = 0 if args.selection == "clipboard" else 2  # set_selection, set_primary_selection
    wayland.request(device, opcode, wl_uint(source))
    wayland.roundtrip()
    write_status(args.ready_file, f"owner selection={args.selection} types={','.join(contents)}")
    serve_until(args.stop_file, args.hold_ms, lambda: wayland.dispatch(0.05), lambda: state["cancelled"])
    note(f"served {state['requests']} request(s), cancelled={state['cancelled']}")
    return EXIT_OK


def cmd_wl_paste(args):
    wayland = Wayland()
    manager, seat = bind_data_control(wayland, args.selection)
    offers = {}
    current = {}

    def offer_event(offer, opcode, payload):
        if opcode == 0:  # offer(mime_type)
            offers[offer].append(WlReader(payload).string())

    def device_event(opcode, payload):
        reader = WlReader(payload)
        if opcode == 0:  # data_offer(new_id)
            offer = reader.uint()
            offers[offer] = []
            wayland.handlers[offer] = lambda op, data, offer=offer: offer_event(offer, op, data)
        elif opcode == 1:  # selection(offer or null)
            current["clipboard"] = reader.uint()
        elif opcode == 3:  # primary_selection(offer or null)
            current["primary"] = reader.uint()

    device = wayland.new_id(device_event)
    wayland.request(manager, 1, wl_uint(device) + wl_uint(seat))  # get_data_device
    wayland.roundtrip()

    def wanted_offer():
        offer = current.get(args.selection)
        if not offer:
            return None
        if args.list_types or args.type in offers.get(offer, []):
            return offer
        return None

    deadline = time.monotonic() + args.wait_ms / 1000
    while wanted_offer() is None and time.monotonic() < deadline:
        wayland.dispatch(0.05)

    offer = current.get(args.selection)
    if args.list_types:
        for mime_type in offers.get(offer, []):
            print(mime_type)
        return EXIT_OK if offer else EXIT_NOT_AVAILABLE
    if wanted_offer() is None:
        available = ", ".join(offers.get(offer, [])) or "nothing"
        note(f"{args.selection} does not offer {args.type}; it offers: {available}")
        return EXIT_NOT_AVAILABLE

    read_end, write_end = os.pipe()
    wayland.request(offer, 0, wl_string(args.type), fds=[write_end])  # receive
    os.close(write_end)
    wayland.roundtrip()
    chunks = []
    while True:
        if not select.select([read_end], [], [], args.read_timeout_ms / 1000)[0]:
            note(f"no data on the pipe for {args.read_timeout_ms} ms")
            return EXIT_TIMEOUT
        chunk = os.read(read_end, 65536)
        if not chunk:
            break
        chunks.append(chunk)
    write_output(args.out, b"".join(chunks))
    return EXIT_OK


# A keymap with a single key, in the form wtype uses: the compositor resolves
# the two includes and hands its clients the complete keymap.
KEYMAP = """xkb_keymap {
xkb_keycodes "(unnamed)" { minimum = 8; maximum = 10; <K1> = 9; };
xkb_types "(unnamed)" { include "complete" };
xkb_compatibility "(unnamed)" { include "complete" };
xkb_symbols "(unnamed)" { key <K1> {[a]}; };
};
"""
KEY_K1 = 1  # evdev code: XKB keycode 9 minus 8


def cmd_wl_key(args):
    wayland = Wayland()
    seat, _ = wayland.bind("wl_seat", 1)
    manager, _ = wayland.bind("zwp_virtual_keyboard_manager_v1", 1)
    keyboard = wayland.new_id()
    wayland.request(manager, 0, wl_uint(seat) + wl_uint(keyboard))  # create_virtual_keyboard
    keymap = KEYMAP.encode() + b"\0"
    fd = os.memfd_create("mimir-probe-keymap")
    os.write(fd, keymap)
    wayland.request(keyboard, 0, wl_uint(1) + wl_uint(len(keymap)), fds=[fd])  # keymap(xkb_v1)
    os.close(fd)
    wayland.roundtrip()
    # Clients bind wl_keyboard only after they see the new seat capability.
    time.sleep(args.settle_ms / 1000)
    for _ in range(args.count):
        for pressed in (1, 0):
            now = int(time.monotonic() * 1000) & 0xFFFFFFFF
            wayland.request(keyboard, 1, wl_uint(now) + wl_uint(KEY_K1) + wl_uint(pressed))  # key
            wayland.roundtrip()
            time.sleep(0.04)
        time.sleep(args.gap_ms / 1000)
    write_status(args.ready_file, f"pressed count={args.count}")
    serve_until(args.stop_file, args.hold_ms, lambda: wayland.dispatch(0.05))
    wayland.request(keyboard, 3)  # destroy
    wayland.roundtrip()
    return EXIT_OK


# --------------------------------------------------------------------------
# X11
# --------------------------------------------------------------------------

X_ATOM = 4  # predefined atom ATOM
X_EVENT_PROPERTY_CHANGE = 0x00400000
X_CW_EVENT_MASK = 0x00000800
X_PROPERTY_NEW_VALUE = 0
X_PROPERTY_DELETE = 1


class X11:
    """A minimal X11 client for selection transfers over the local socket."""

    def __init__(self):
        display = os.environ.get("DISPLAY", "")
        if not display.startswith(":"):
            raise ProbeError(f"DISPLAY must name a local display, got {display!r}")
        number = int(display[1:].split(".")[0])
        if number == 0:
            raise ProbeError("refusing to use the session display :0")
        self.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.sock.connect(f"/tmp/.X11-unix/X{number}")
        self.sock.sendall(struct.pack("<BxHHHHxx", 0x6C, 11, 0, 0, 0))
        status, _, _, _, length = struct.unpack("<BBHHH", self._receive(8))
        body = self._receive(length * 4)
        if status != 1:
            raise ProbeError(f"the X server refused the connection: {body!r}")
        (_, id_base, id_mask, _, vendor_length, max_request, _, format_count) = struct.unpack_from(
            "<IIIIHHBB", body
        )
        offset = 32 + vendor_length + pad4(vendor_length) + 8 * format_count
        (self.root,) = struct.unpack_from("<I", body, offset)
        self.id_base, self.id_mask = id_base, id_mask
        self.next_resource = 1
        self.sequence = 0
        self.events = collections.deque()
        self.atoms = {}
        self.max_units = max_request
        self._enable_big_requests()

    def _receive(self, length, timeout=None):
        """Reads exactly `length` bytes; `None` if nothing arrives in time."""
        data = bytearray()
        while len(data) < length:
            if not data and timeout is not None:
                if not select.select([self.sock], [], [], timeout)[0]:
                    return None
            chunk = self.sock.recv(length - len(data))
            if not chunk:
                raise ProbeError("the X server closed the connection")
            data += chunk
        return bytes(data)

    def _request(self, opcode, detail, body=b""):
        body += b"\0" * pad4(len(body))
        units = 1 + len(body) // 4
        if units <= 0xFFFF:
            header = struct.pack("<BBH", opcode, detail, units)
        elif units + 1 <= self.max_units:
            header = struct.pack("<BBHI", opcode, detail, 0, units + 1)
        else:
            raise ProbeError("request larger than the X server accepts")
        self.sock.sendall(header + body)
        self.sequence = (self.sequence + 1) & 0xFFFF

    def _packet(self, timeout=None):
        packet = self._receive(32, timeout)
        if packet is not None and packet[0] == 1:
            (extra,) = struct.unpack_from("<I", packet, 4)
            packet += self._receive(extra * 4)
        return packet

    def _reply(self):
        while True:
            packet = self._packet(10)
            if packet is None:
                raise ProbeError("the X server does not answer", EXIT_TIMEOUT)
            if packet[0] == 1:
                return packet
            if packet[0] == 0:
                (sequence,) = struct.unpack_from("<H", packet, 2)
                if sequence == self.sequence:
                    raise ProbeError(f"X error {packet[1]} for request {packet[10]}")
                note(f"ignoring X error {packet[1]} for request {packet[10]}")
            else:
                self.events.append(packet)

    def next_event(self, timeout):
        """Returns the next event, or `None`. Errors of earlier requests are logged."""
        deadline = time.monotonic() + timeout
        while True:
            if self.events:
                return self.events.popleft()
            packet = self._packet(max(0.0, deadline - time.monotonic()))
            if packet is None:
                return None
            if packet[0] == 0:
                # Typically BadWindow: the requestor closed its window.
                note(f"ignoring X error {packet[1]} for request {packet[10]}")
                continue
            return packet

    def _enable_big_requests(self):
        name = b"BIG-REQUESTS"
        self._request(98, 0, struct.pack("<Hxx", len(name)) + name)  # QueryExtension
        reply = self._reply()
        if reply[8]:
            self._request(reply[9], 0)  # BigReqEnable
            (self.max_units,) = struct.unpack_from("<I", self._reply(), 8)

    def atom(self, name):
        if name not in self.atoms:
            data = name.encode()
            self._request(16, 0, struct.pack("<Hxx", len(data)) + data)  # InternAtom
            (self.atoms[name],) = struct.unpack_from("<I", self._reply(), 8)
        return self.atoms[name]

    def atom_name(self, atom):
        self._request(17, 0, struct.pack("<I", atom))  # GetAtomName
        reply = self._reply()
        (length,) = struct.unpack_from("<H", reply, 8)
        return reply[32 : 32 + length].decode()

    def create_window(self, event_mask):
        window = self.id_base | (self.next_resource & self.id_mask)
        self.next_resource += 1
        body = struct.pack(
            "<IIhhHHHHII", window, self.root, 0, 0, 1, 1, 0, 0, 0, X_CW_EVENT_MASK
        ) + struct.pack("<I", event_mask)
        self._request(1, 0, body)  # CreateWindow, never mapped
        return window

    def select_property_events(self, window):
        body = struct.pack("<III", window, X_CW_EVENT_MASK, X_EVENT_PROPERTY_CHANGE)
        self._request(2, 0, body)  # ChangeWindowAttributes

    def set_selection_owner(self, window, selection):
        self._request(22, 0, struct.pack("<III", window, selection, 0))

    def selection_owner(self, selection):
        self._request(23, 0, struct.pack("<I", selection))
        return struct.unpack_from("<I", self._reply(), 8)[0]

    def convert_selection(self, window, selection, target, prop):
        self._request(24, 0, struct.pack("<IIIII", window, selection, target, prop, 0))

    def change_property(self, window, prop, kind, unit_bits, data):
        units = len(data) // (unit_bits // 8)
        self._request(18, 0, struct.pack("<IIIB3xI", window, prop, kind, unit_bits, units) + data)

    def delete_property(self, window, prop):
        self._request(19, 0, struct.pack("<II", window, prop))

    def take_property(self, window, prop):
        """Reads and deletes a property. Returns (type, unit bits, value)."""
        body = struct.pack("<IIIII", window, prop, 0, 0, 0x1FFFFFFF)
        self._request(20, 1, body)  # GetProperty with delete
        reply = self._reply()
        kind, _, units = struct.unpack_from("<III", reply, 8)
        return kind, reply[1], reply[32 : 32 + units * (reply[1] // 8)]

    def notify_selection(self, requestor, selection, target, prop, timestamp):
        event = struct.pack("<BxHIIIII8x", 31, 0, timestamp, requestor, selection, target, prop)
        self._request(25, 0, struct.pack("<II", requestor, 0) + event)  # SendEvent

    def sync(self):
        self._request(43, 0)  # GetInputFocus
        self._reply()


X_SELECTIONS = {"clipboard": "CLIPBOARD", "primary": "PRIMARY"}


def cmd_x_copy(args):
    x = X11()
    contents = {x.atom(name): data for name, data in read_contents(args).items()}
    selection = x.atom(X_SELECTIONS[args.selection])
    targets, incr = x.atom("TARGETS"), x.atom("INCR")
    window = x.create_window(0)
    x.set_selection_owner(window, selection)
    if x.selection_owner(selection) != window:
        raise ProbeError("could not become the selection owner")
    types = ",".join(x.atom_name(atom) for atom in contents)
    write_status(args.ready_file, f"owner selection={args.selection} types={types}")

    # Body size that still fits one request; BIG-REQUESTS raises it to megabytes.
    single_limit = x.max_units * 4 - 64
    transfers = {}
    state = {"lost": False, "requests": 0}

    def step():
        event = x.next_event(0.05)
        if event is None:
            return
        code = event[0] & 0x7F
        if code == 29:  # SelectionClear
            if struct.unpack_from("<I", event, 12)[0] == selection:
                state["lost"] = True
        elif code == 30:  # SelectionRequest
            timestamp, _, requestor, asked, target, prop = struct.unpack_from("<IIIIII", event, 4)
            state["requests"] += 1
            if args.stall:
                return  # never answer: the requestor has to time out
            prop = prop or target
            if asked != selection:
                x.notify_selection(requestor, asked, target, 0, timestamp)
            elif target == targets:
                atoms = struct.pack(f"<{len(contents) + 1}I", targets, *contents)
                x.change_property(requestor, prop, X_ATOM, 32, atoms)
                x.notify_selection(requestor, asked, target, prop, timestamp)
            elif target in contents:
                data = contents[target]
                if args.incr or len(data) > single_limit:
                    x.select_property_events(requestor)
                    x.change_property(requestor, prop, incr, 32, struct.pack("<I", len(data)))
                    transfers[(requestor, prop)] = [target, data, 0]
                else:
                    x.change_property(requestor, prop, target, 8, data)
                x.notify_selection(requestor, asked, target, prop, timestamp)
            else:
                x.notify_selection(requestor, asked, target, 0, timestamp)
        elif code == 28:  # PropertyNotify
            requestor, prop, _, change = struct.unpack_from("<IIIB", event, 4)
            transfer = transfers.get((requestor, prop))
            if transfer and change == X_PROPERTY_DELETE:
                target, data, offset = transfer
                chunk = data[offset : offset + args.chunk]
                if args.chunk_delay_ms:
                    time.sleep(args.chunk_delay_ms / 1000)
                x.change_property(requestor, prop, target, 8, chunk)
                transfer[2] = offset + len(chunk)
                if not chunk:  # the empty chunk ends an INCR transfer
                    del transfers[(requestor, prop)]

    serve_until(args.stop_file, args.hold_ms, step, lambda: state["lost"])
    note(f"served {state['requests']} request(s), lost={state['lost']}")
    return EXIT_OK


def x_fetch(x, window, prop, selection, target, timeout):
    """Converts a selection. Returns (type, unit bits, value) or `None`."""
    incr = x.atom("INCR")
    x.delete_property(window, prop)
    x.convert_selection(window, selection, target, prop)
    x.sync()
    deadline = time.monotonic() + timeout
    while True:
        event = x.next_event(max(0.0, deadline - time.monotonic()))
        if event is None:
            raise ProbeError("the selection owner does not answer", EXIT_TIMEOUT)
        if event[0] & 0x7F == 31:  # SelectionNotify
            _, _, _, _, answered = struct.unpack_from("<IIIII", event, 4)
            if answered == 0:
                return None
            break
    kind, unit_bits, value = x.take_property(window, prop)
    if kind != incr:
        return kind, unit_bits, value
    chunks = []
    while True:
        event = x.next_event(max(0.0, deadline - time.monotonic()))
        if event is None:
            raise ProbeError("the INCR transfer stalled", EXIT_TIMEOUT)
        if event[0] & 0x7F != 28:  # PropertyNotify
            continue
        changed_window, changed, _, change = struct.unpack_from("<IIIB", event, 4)
        if (changed_window, changed, change) != (window, prop, X_PROPERTY_NEW_VALUE):
            continue
        kind, unit_bits, value = x.take_property(window, prop)
        if not value:
            return kind, unit_bits, b"".join(chunks)
        chunks.append(value)
        deadline = time.monotonic() + timeout


def cmd_x_paste(args):
    x = X11()
    selection = x.atom(X_SELECTIONS[args.selection])
    target = x.atom("TARGETS" if args.list_types else args.type)
    window = x.create_window(X_EVENT_PROPERTY_CHANGE)
    prop = x.atom("MIMIR_PROBE_SELECTION")
    deadline = time.monotonic() + args.wait_ms / 1000
    while True:
        result = x_fetch(x, window, prop, selection, target, args.read_timeout_ms / 1000)
        if result is not None or time.monotonic() >= deadline:
            break
        time.sleep(0.05)
    if result is None:
        owner = x.selection_owner(selection)
        wanted = "TARGETS" if args.list_types else args.type
        note(f"{args.selection} (owner window {owner:#x}) refused the target {wanted}")
        return EXIT_NOT_AVAILABLE
    _, _, value = result
    if args.list_types:
        for (atom,) in struct.iter_unpack("<I", value):
            print(x.atom_name(atom))
        return EXIT_OK
    write_output(args.out, value)
    return EXIT_OK


# --------------------------------------------------------------------------
# Shared
# --------------------------------------------------------------------------


def read_contents(args):
    """The `--type NAME --file PATH` pairs as an ordered {type: bytes} map."""
    if not args.type or len(args.type) != len(args.file or []):
        raise ProbeError("give one --file for every --type")
    contents = {}
    for name, path in zip(args.type, args.file):
        with open(path, "rb") as handle:
            contents[name] = handle.read()
    return contents


def write_output(path, data):
    if path:
        with open(path, "wb") as handle:
            handle.write(data)
    else:
        sys.stdout.buffer.write(data)
        sys.stdout.buffer.flush()


def cmd_make_png(args):
    """Writes an 8-bit RGB PNG. Noise keeps it from compressing to nothing."""

    def chunk(kind, data):
        body = kind + data
        return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body))

    generator = random.Random(args.seed)
    rows = []
    for y in range(args.height):
        if args.noise:
            row = generator.randbytes(args.width * 3)
        else:
            row = bytes(
                value
                for x in range(args.width)
                for value in (x * 255 // max(1, args.width - 1), y * 255 // max(1, args.height - 1), 96)
            )
        rows.append(b"\0" + row)
    header = struct.pack(">IIBBBBB", args.width, args.height, 8, 2, 0, 0, 0)
    png = (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", header)
        + chunk(b"IDAT", zlib.compress(b"".join(rows), 6))
        + chunk(b"IEND", b"")
    )
    write_output(args.out, png)
    return EXIT_OK


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    commands = parser.add_subparsers(dest="command", required=True)

    def add_serving(command):
        command.add_argument("--selection", choices=["clipboard", "primary"], default="clipboard")
        command.add_argument("--type", action="append", help="MIME type or X11 target to offer")
        command.add_argument("--file", action="append", help="content for the preceding --type")
        command.add_argument("--stall", action="store_true", help="own the selection, never answer")
        command.add_argument("--hold-ms", type=int, default=30000)
        command.add_argument("--ready-file")
        command.add_argument("--stop-file")

    def add_reading(command):
        command.add_argument("--selection", choices=["clipboard", "primary"], default="clipboard")
        command.add_argument("--type", help="MIME type or X11 target to request")
        command.add_argument("--list-types", action="store_true")
        command.add_argument("--out", help="write the bytes here instead of stdout")
        command.add_argument("--wait-ms", type=int, default=0, help="poll this long for the type")
        command.add_argument("--read-timeout-ms", type=int, default=5000)

    command = commands.add_parser("wl-copy")
    add_serving(command)
    command.set_defaults(run=cmd_wl_copy)

    command = commands.add_parser("wl-paste")
    add_reading(command)
    command.set_defaults(run=cmd_wl_paste)

    command = commands.add_parser("wl-key")
    command.add_argument("--count", type=int, default=1)
    command.add_argument("--settle-ms", type=int, default=400)
    command.add_argument("--gap-ms", type=int, default=100)
    command.add_argument("--hold-ms", type=int, default=0)
    command.add_argument("--ready-file")
    command.add_argument("--stop-file")
    command.set_defaults(run=cmd_wl_key)

    command = commands.add_parser("x-copy")
    add_serving(command)
    command.add_argument("--incr", action="store_true", help="always transfer incrementally")
    command.add_argument("--chunk", type=int, default=65536, help="INCR chunk size in bytes")
    command.add_argument("--chunk-delay-ms", type=int, default=0)
    command.set_defaults(run=cmd_x_copy)

    command = commands.add_parser("x-paste")
    add_reading(command)
    command.set_defaults(run=cmd_x_paste)

    command = commands.add_parser("make-png")
    command.add_argument("--width", type=int, required=True)
    command.add_argument("--height", type=int, required=True)
    command.add_argument("--seed", type=int, default=4)
    command.add_argument("--noise", action="store_true")
    command.add_argument("--out", required=True)
    command.set_defaults(run=cmd_make_png)

    args = parser.parse_args()
    if args.command in ("wl-paste", "x-paste") and not (args.type or args.list_types):
        parser.error("give --type or --list-types")
    try:
        return args.run(args)
    except ProbeError as error:
        note(str(error))
        return error.status


if __name__ == "__main__":
    sys.exit(main())
