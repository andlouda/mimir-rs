import signal, socket, sys
signal.alarm(2)
def late(number, frame):
    sys.exit(0)
signal.signal(signal.SIGALRM, late)
def fits(value, most, allowed):
    return type(value) is str and 0 < len(value) <= most and not value.strip(allowed)
len(sys.argv) == 5 or sys.exit(0)
p, m, e, n = sys.argv[1:]
A = "abcdefghijklmnopqrstuvwxyz"
I = A + A.upper() + "0123456789-"
(p and len(m) == 32 and fits(m, 32, "0123456789abcdef") and fits(e, 32, A + A.upper()) and (n == "" or fits(n, 32, A + "_"))) or sys.exit(0)
x = ""
try:
    try:
        signal.alarm(1)
        from json import loads
        d = sys.stdin.buffer.read(1048577)
        j = loads(d) if len(d) <= 1048576 else None
        if type(j) is dict:
            for k, most, allowed in (("tool_use_id", 64, I + "_"), ("agent_id", 64, I + "_"), ("session_id", 64, I), ("source", 32 if e == "SessionStart" else 0, A + "_")):
                v = j.get(k)
                if fits(v, most, allowed):
                    x += ",\"" + k + "\":\"" + v + "\""
    finally:
        signal.alarm(0)
except BaseException:
    x = ""
signal.alarm(1)
l = "{\"v\":1,\"mark\":\"" + m + "\",\"event\":{\"hook_event_name\":\"" + e + "\"" + (",\"notification_type\":\"" + n + "\"" if n else "") + x + "}}\n"
s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
s.connect(p)
s.sendall(l.encode())
s.shutdown(socket.SHUT_WR)
s.recv(1)
while sys.stdin.buffer.read(65536):
    pass
