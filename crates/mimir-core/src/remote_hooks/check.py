import _signal; _signal.alarm(3); import errno, json, os, re, signal, socket, sys
R = {"deny": "Mimir blocks this call: it names SSH keys or SSH directories (rule %s). Do not look for another way to reach them; tell the user.", "ask": "Mimir asks the user to confirm this call (rule %s)."}
A = sys.argv[1:2] == ["autonomous"]
c = None
o = "undecided"
O = "mimir-rs"
K = ("id_rsa", "id_dsa", "id_ecdsa", "id_ed25519")
P = ("ssh-keygen", "ssh-add", "ssh-agent", "ssh-keyscan", "ssh-copy-id")
U = ("share", "state", "config", ".config", "cache", ".cache", "XDG_DATA_HOME", "XDG_STATE_HOME", "XDG_CONFIG_HOME", "XDG_RUNTIME_DIR")
S = ("ssh", "scp", "sftp", "sshfs", "autossh", "mosh")
def out(x):
    signal.alarm(0)
    sys.stdout.write(x + "\n")
    sys.stdout.flush()
    os._exit(0)
def none():
    out("none")
def say(d, r):
    out(json.dumps({"hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": d, "permissionDecisionReason": R[d] % r}}))
def fail(r):
    if o == "deny":
        say("deny", "ssh_files")
    say("ask", "hidden_glob" if o == "hidden_glob" else r)
def away(r):
    if A and o is None:
        none()
    fail(r)
def hook(k, v, b):
    fail("mimir_late" if issubclass(k, socket.timeout) else "mimir_unreadable" if issubclass(k, ConnectionError) else "check_failed")
sys.excepthook = hook
signal.signal(signal.SIGALRM, lambda n, f: fail("mimir_late"))
V = r"\s;|&<>()`${}\x21/"
X = "[" + V + "=:,~@]"
Y = "(?=" + X + r"|\Z)"
T = "(?=" + X + r"|[*?\[-]|\Z)"
LT = re.compile(r"(?:\A|" + X + r")(?:\.ssh" + Y + r"|id_(?:rsa|dsa|ecdsa|ed25519)(?=" + X + r"|[.*?\[_-]|\Z)|ssh-(?:keygen|add|agent|keyscan|copy-id)" + Y + r"|ssh_host_[A-Za-z0-9_.-]{0,64}_key(?=" + X + r"|\.|\Z)|\." + O + T + "|" + O + r"-(?:[A-Za-z0-9_-]{0,64}-)?record" + Y + r")|(?:\A|[" + V + r"])(?:share|state|\.?config|\.?cache|XDG_(?:DATA|STATE|CONFIG)_HOME|XDG_RUNTIME_DIR|[0-9]{1,32})\}?/" + O + T + r"|etc/ssh" + Y + r"|(?i:identityfile|certificatefile|\.p(?:em|pk)" + Y + ")")
def dq(s):
    return re.sub(r"[\x27\x22\\]", "", s)
def jn(s):
    return re.sub(r"\\\n", "", s)
def W(u):
    return [w for w in re.split(r"[\s;|&<>()`]+", u) if w]
def si(ws):
    n = False
    for x in ws:
        if n and re.match("-[0-9A-Za-z]*i", x):
            return True
        n = n or re.split("[=/]", x)[-1] in S
    return False
def lt(v):
    v = dq(v)
    return LT.search(v) is not None or si(W(v))
L = "abcdefghijklmnopqrstuvwxyz"
N = "0123456789"
KN = {"alpha": L, "lower": L, "alnum": L + N, "word": L + N + "_", "digit": N, "xdigit": N + "abcdef", "punct": "._-", "graph": L + N + "._-", "print": L + N + "._-", "ascii": L + N + "._-"}
def sy(t, C, i):
    if t[i] == "[" and i + 2 < len(t) and t[i + 1] in ":=.":
        z = C[i + 2]
        if z > i + 2 and t[z - 1] == t[i + 1]:
            return t[i + 1], t[i + 2:z - 1], z + 1
    return None
def mb(t, C, i):
    y = sy(t, C, i)
    if y is None:
        return t[i], t[i], i + 1
    if y[0] == ":":
        return KN.get(y[1], ""), None, y[2]
    if len(y[1]) == 1:
        return y[1], y[1], y[2]
    return "", None, y[2]
def cs(t, C, i):
    v = i < len(t) and t[i] in "\x21^"
    if v:
        i += 1
    f = i
    s = set()
    while i < len(t):
        if t[i] == "]" and i > f:
            return (set() if v else s), i + 1
        m, a, i = mb(t, C, i)
        s.update(m)
        if a and i + 1 < len(t) and t[i] == "-" and not t[i + 1] == "]":
            m, b, j = mb(t, C, i + 1)
            if b:
                s.update(map(chr, range(ord(a), min(ord(b), 127) + 1)))
                i = j
    return None
GM = {}
def gp(t):
    if t not in GM:
        GM[t] = pc(t) if re.search(r"[*?\[]", t) else None
    return GM[t]
def pc(t):
    C = [-1] * len(t)
    z = -1
    for i in range(len(t) - 1, -1, -1):
        if t[i] == "]":
            z = i
        C[i] = z
    q = []
    w = u = False
    i = 0
    while i < len(t):
        x = t[i]
        if x == "[" and (not u or sy(t, C, i)):
            k = cs(t, C, i + 1)
            if k:
                q.append(k[0])
                i = k[1]
                w = True
                continue
            u = True
        i += 1
        if x in "*?":
            w = True
        if not (x == "*" and q[-1:] == ["*"]):
            q.append(x)
    return q if w else None
def ft(x, a):
    if type(x) is set:
        return int(a in x)
    return 0 if x == "?" else 1 if x == a else None
def pl(q):
    return sum(type(x) is str and x not in "*?" for x in q)
def nm(q, s, h=False):
    b = [0] + [-1] * len(s)
    g = -1
    for x in q:
        if x == "*":
            for i in range(1, len(b)):
                b[i] = max(b[i], b[i - 1])
        else:
            for i in range(len(s), 0, -1):
                n = ft(x, s[i - 1]) if b[i - 1] >= 0 else None
                b[i] = -1 if n is None else b[i - 1] + n
            b[0] = -1
        g = max(g, b[-1])
    return g if h else b[-1]
def bg(q, s):
    n = 0
    for i, a in enumerate(s):
        if i >= len(q):
            return -1
        if q[i] == "*":
            return n if n >= 3 else -1
        f = ft(q[i], a)
        if f is None:
            return -1
        n += f
    return n
def sd(t):
    if t == ".ssh":
        return 2
    q = gp(t)
    n = nm(q, ".ssh") if q else -1
    return 2 if n >= 2 else 1 if n >= 0 and t[0] == "." else 0
def dn(t, s):
    if t == s or t.startswith(s + "-"):
        return True
    q = gp(t)
    if not q:
        return False
    n = nm(q, s + "-", True)
    return nm(q, s) >= 4 or n >= 4 or (n >= 3 and pl(q) >= 4)
def hd(t):
    return (t[:1] == "." and dn(t, "." + O)) or (t.startswith(O + "-") and t.endswith("-record"))
def ky(t):
    l = t.lower()
    if l.endswith((".pem", ".ppk")) or t in P or (t.startswith("ssh_host_") and (t.endswith("_key") or "_key." in t)):
        return True
    if any(t == k or (t.startswith(k) and t[len(k)] in "._-") for k in K):
        return True
    q = gp(l)
    if not q:
        return False
    p = pl(q)
    r = q[::-1]
    f = [bg(r, "mep."), bg(r, "kpp."), bg(q, "ssh_host_")]
    for k in K:
        f += [nm(q, k)] + [bg(q, k + n) for n in "._-"]
    return any(n >= 0 and max(n, p) >= 3 for n in f)
def nc(x):
    s = re.split("[=:,~@]", x)
    return [x] + s if len(s) > 1 else s
def wd(w):
    C = w.split("/")
    g = 0
    for j, x in enumerate(C):
        for y in nc(x):
            n = sd(y)
            if n == 2 or hd(y) or ky(y):
                return 2
            g = max(g, n)
        if j + 1 == len(C):
            break
        Z = nc(C[j + 1])[:2]
        q = gp(x)
        if x.endswith("etc") or (q and nm(q, "etc") >= 0):
            for y in Z:
                q = gp(y)
                if y == "ssh" or (q and nm(q, "ssh") >= 2):
                    return 2
        if (x.strip("${}") in U or x.isdigit()) and any(dn(y, O) for y in Z):
            return 2
    return g
def rl(ws):
    d = m = False
    b = ""
    for x in ws:
        C = x.rstrip("/").split("/")
        z = C[-1]
        d = d or (C[-2:-1] == ["user"] and z.isdigit()) or (z.strip("${}") in U and (len(C) > 1 or "$" in x or b in ("cd", "pushd")))
        m = m or dn(re.sub(r"\A(?:\./)+", "", x).split("/")[0], O)
        b = x
    return d and m
def gd(x):
    return re.search(r"(?:\A|=)GLOBIGNORE\+*(?:=|\Z)", x) is not None or re.match(r"(?i)(?:[-+][a-z]*|(?:no)?)(?:dotglob|globdots)\Z", x.replace("_", "")) is not None
def br(w):
    a = [re.sub(r"\{([^{},]*)\}", lambda m: "*" if ".." in m.group(1) else m.group(0), w)]
    d = []
    while a:
        if len(a) + len(d) > 64:
            return None
        s = a.pop()
        m = re.search(r"\{([^{},]*,[^{}]*)\}", s)
        if m is None:
            d.append(s)
            continue
        k = m.group(1).split(",")
        if len(k) > 64:
            return None
        a.extend(s[:m.start()] + x + s[m.end():] for x in k)
    return d
def ch(m):
    n = int(m.group(4), 8) if m.group(4) else int(m.group(1) or m.group(2) or m.group(3), 16)
    return chr(n) if n < 1114112 else m.group(0)
def dc(s):
    return re.sub(r"\\(?:[xX]([0-9a-fA-F]{1,2})|u([0-9a-fA-F]{1,4})|U([0-9a-fA-F]{1,8})|([0-7]{1,3}))", ch, s)
def nv(s):
    return re.sub(r"\$(?:\{[^}]*(?:\}|\Z)|[A-Za-z0-9_]+|(?=[\x27\x22]))", "", s)
def eo(m):
    k = m.group(1)
    a = m.group(2).split("|")
    if k == "@":
        return a[0] if len(a) < 2 else "{" + ",".join(a) + "}"
    return "{," + ",".join(a) + "}" if k == "?" else "*"
def eg(s):
    for n in range(8):
        z = re.sub(r"([?*+@\x21])\(([^()]*)\)", eo, s)
        if z == s:
            break
        s = z
    return s
def fm(v):
    return {z for u in (v, jn(v)) for y in (u, dc(u), nv(u), nv(dc(u))) for z in (y, eg(y))}
def vd(v):
    if len(v) > 16384:
        return "undecided"
    g = None
    for s in fm(v):
        s = dq(s)
        w = W(s)
        if re.search("(?i)identityfile|certificatefile", s) or si(w):
            return "deny"
        if rl(w):
            g = g or "undecided"
        for x in w:
            b = br(x)
            if b is None:
                g = g or "undecided"
                continue
            if any(map(gd, b)):
                g = g or "undecided"
            n = max(map(wd, b))
            if n == 2:
                return "deny"
            if n == 1:
                g = "hidden_glob"
    return g
def off(t):
    r = [vd(v) for v in c.values()]
    for k in ("deny", "hidden_glob", "undecided"):
        if k in r:
            return k
    return "variables" if t == "Bash" and re.search("[$`]", c.get("command", "")) else None
p = os.environ.get("MIMIR_HOOK_SOCKET", "")
D = (sys.argv[2:3] or [""])[0]
def cx(q):
    k = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    k.settimeout(0.5)
    n = k.connect_ex(q)
    k.close()
    return n
def hs():
    return any(cx(os.path.join(D, n)) not in (errno.ENOENT, errno.ECONNREFUSED) for n in (os.listdir(D) if D and os.path.isdir(D) else []) if n.startswith("hook-") and n.endswith(".sock"))
F = {"Bash": ["command"], "Read": ["file_path"], "Edit": ["file_path"], "Write": ["file_path"], "MultiEdit": ["file_path"], "NotebookEdit": ["notebook_path"], "Glob": ["pattern", "path"], "Grep": ["path", "glob"]}
d = sys.stdin.buffer.read(8388609)
len(d) <= 8388608 or say("ask", "too_long")
e = json.loads(d)
type(e) is dict or say("ask", "check_failed")
t = e.get("tool_name")
type(t) is str or say("ask", "check_failed")
t in F or none()
i = e.get("tool_input")
type(i) is dict or say("ask", "check_failed")
c = {k: i[k] for k in F[t] if type(i.get(k)) is str}
o = "deny" if any(lt(v) or lt(jn(v)) for v in c.values()) else "undecided"
if o == "undecided":
    o = off(t)
p or (fail if hs() else away)("mimir_unreachable")
l = (json.dumps({"v": 1, "mark": os.environ.get("MIMIR_PANE_MARK", ""), "check": {"tool_name": t, "tool_input": c}}) + "\n").encode()
len(l) <= 65537 or fail("too_long")
s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
s.settimeout(2.5)
x = s.connect_ex(p)
x == 0 or (away if x in (errno.ENOENT, errno.ECONNREFUSED) else fail)("mimir_unreachable")
s.sendall(l)
s.shutdown(socket.SHUT_WR)
a = s.makefile("rb").readline(64)
o == "deny" and say("deny", "ssh_files")
a or fail("mimir_unreadable")
if a == b"none\n":
    none() if o in (None, "variables") else fail("undecided")
w = a.decode("ascii", "replace").rstrip("\n").split(" ")
(a.endswith(b"\n") and len(w) == 2 and w[0] in R and 0 < len(w[1]) <= 32 and all(x in "abcdefghijklmnopqrstuvwxyz_" for x in w[1])) or say("ask", "mimir_unreadable")
say(w[0], w[1])
