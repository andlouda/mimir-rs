import _signal; _signal.alarm(3); import errno, json, os, pwd, re, select, signal, socket, sys
R = {"deny": "Mimir blocks this call: it names SSH keys or SSH directories (rule %s). Do not look for another way to reach them; tell the user.", "ask": "Mimir asks the user to confirm this call (rule %s).", "bar": "Mimir blocks this call: the user bars this kind of command on this host (rule %s). Do not look for another way to do it; tell the user.", "may": "Mimir blocks this call: it can reach SSH files or directories of Mimir (rule %s). Write the path out, or tell the user.", "hook": "Mimir blocks this call: it can change the settings or the program of the checking hook (rule %s). Do not look for another way to do it; tell the user.", "plain": "Mimir blocks this call: it cannot tell which program this command runs (rule %s). Write the name of the program out plainly: no variable, wildcard, brace, backslash or substitution in it.", "long": "Mimir blocks this call: it is too long to be read (rule %s). Split it into shorter commands, or tell the user."}
RM = {"ssh_files": "deny", "bar": "bar", "hook_files": "hook", "program_unreadable": "plain", "too_long": "long"}
A = sys.argv[1:2] == ["autonomous"]
H = (sys.argv[3:4] or [""])[0]
B = [x.split(":") for x in H[4:].split(",")] if H[:4] == "bar=" else None
c = None
cw = None
J = None
HM = []
o = "undecided"
O = "mimir-rs"
K = ("id_rsa", "id_dsa", "id_ecdsa", "id_ed25519")
P = ("ssh-keygen", "ssh-add", "ssh-agent", "ssh-keyscan", "ssh-copy-id")
U = ("share", "state", "config", ".config", "cache", ".cache", "XDG_DATA_HOME", "XDG_STATE_HOME", "XDG_CONFIG_HOME", "XDG_RUNTIME_DIR")
S = ("ssh", "scp", "sftp", "sshfs", "autossh", "mosh")
Z = []
def out(x):
    k = [x]
    Z.append(k)
    if Z[0] is not k:
        return
    signal.alarm(0)
    os.write(1, (x + "\n").encode())
    os._exit(0)
def none():
    out("none")
def say(d, r):
    out(json.dumps({"hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": d, "permissionDecisionReason": R[d if d == "ask" else RM.get(r, "may")] % r}}))
def fail(r):
    if o == "deny":
        say("deny", "ssh_files")
    if o == "bar":
        say("deny", "bar")
    if B is not None and (o in ("program_unreadable", "too_long") or A and o in ("hidden_glob", "own_directory", "hook_files", "dot_globs")):
        say("deny", o)
    say("ask", o if o in ("hidden_glob", "program_unreadable", "too_long") else r)
def away(r):
    if A and o is None or B is not None and (o in (None, "variables") or A and o == "undecided"):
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
def qb(s):
    return re.sub(r"\\\]|\x27[^\x27]*\x27|\x22[^\x22]*\x22", lambda m: m.group(0).replace("]", "\x02"), s)
def pk(x):
    return type(x) is str and x[:1] == "/" and len(x.encode("utf-8", "replace")) <= 4096 and not re.search(r"[\x00-\x1f\x7f-\x9f]", x)
def th(s):
    for h in HM:
        h = h.rstrip("/")
        if len(h) > 1:
            s = re.sub(r"(\A|[^\w.\-/])" + re.escape(h) + r"(?=[^\w.\-]|\Z)", lambda m: m.group(1) + "~", s)
    return s
def jn(s):
    return re.sub(r"\\\n", "", s)
def W(u):
    return [w for w in re.split(r"[\s;|&<>()`]+", u) if w]
SV = "BbcDEeFIiJLlmOoPpQRSWw"
def si(ws):
    n = 0
    v = False
    for x in ws:
        if n and v:
            v = False
        elif n and re.match("-[^-]", x):
            for j, y in enumerate(x[1:]):
                if y == "i":
                    return True
                if y in SV:
                    v = j + 2 == len(x)
                    break
        elif n and x[:1] == "-":
            pass
        elif n == 1:
            n = 2
        else:
            n = int(re.split("[=/]", x)[-1] in S)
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
def wd(w, k=True):
    C = w.split("/")
    g = 0
    for j, x in enumerate(C):
        for y in nc(x):
            n = sd(y)
            if n == 2 or hd(y) or (k and ky(y)):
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
        if (x.strip("${}") in U or ug(x.strip("${}")) or re.match(r"[0-9]+\Z", x) or cu(C, j)) and any(dn(y, O) for y in Z):
            return 2
    return g
def rl(ws):
    d = m = False
    b = ""
    for x in ws:
        C = x.rstrip("/").split("/")
        z = C[-1]
        d = d or (C[-2:-1] == ["user"] and z.isdigit()) or ((z.strip("${}") in U or ug(z.strip("${}"))) and (len(C) > 1 or "$" in x or b in ("cd", "pushd")))
        m = m or dn(re.sub(r"\A(?:\./)+", "", x).split("/")[0], O)
        b = x
    return d and m
def cc(p):
    r = []
    for j, x in enumerate(p.split("/")):
        if x == "..":
            if not (len(r) == 1 and re.search(r"(?:\A|[=:,])\Z", r[0])):
                r[-1:] = []
        elif not (x == "." or (x == "" and j > 0)):
            r.append(x)
    return r
def hm(C, i):
    if i < 0:
        return False
    x = C[i]
    return re.match(r"~[A-Za-z0-9_.]*\Z", x) is not None or x.endswith(("$HOME", "${HOME}", ":-~")) or (i >= 2 and im("home", C[i - 1]) and C[i - 2] == "") or (i == 1 and im("root", x) and C[0] == "")
def cu(C, i):
    x = C[i].strip("${}")
    if x in U[6:]:
        return True
    if (im(".config", x) or im(".cache", x)) and hm(C, i - 1):
        return True
    if (im("share", x) or im("state", x)) and i >= 1 and im(".local", C[i - 1]) and hm(C, i - 2):
        return True
    if not (i >= 2 and im("user", C[i - 1]) and im("run", C[i - 2])):
        return False
    return re.match(r"[0-9]+\Z", x) is not None or (re.match(r"[0-9*?\[\]-]+\Z", x) is not None and i >= 3 and re.search(r"(?:\A|[=:,])\Z", C[i - 3]) is not None)
def ug(x):
    q = gp(x)
    return bool(q) and any(not (n[:1] == "." and not x[:1] == ".") and nm(q, n) >= 2 for n in U)
def ui(p):
    C = cc(p)
    n = len(C) - 1
    return n >= 0 and (cu(C, n) or (im(".local", C[n]) and hm(C, n - 1)))
def co(t):
    q = gp(t)
    return bool(q) and (nm(q, O) >= 0 or (nm(q, O + "-", True) >= 0 and all(type(x) is not str or x in "*?" or re.match("[a-z0-9-]", x) for x in q)))
def ow(C):
    return any(cu(C, i) and any(co(z) for z in nc(C[i + 1])[:2]) for i in range(len(C) - 1))
def rv(t):
    return t[:1] not in ("", "/", "~", "$", "-") and "://" not in t
def rp(t):
    m = re.match(r"(?:\$PWD|\$\{PWD\}|~\+)(?:/+|\Z)", t)
    if m:
        return t[m.end():] or "."
    return t if rv(t) else None
def dp(d):
    C = cc(d)
    n = range(len(C) - 1)
    return ".ssh" in C or any(C[i] == "etc" and C[i + 1] == "ssh" for i in n) or any((cu(C, i) and (C[i + 1] + "-").startswith(O + "-")) or (hm(C, i) and (C[i + 1] + "-").startswith("." + O + "-")) for i in n)
def ob(C):
    for i, x in enumerate(C):
        if any(y.startswith(O + "-") and y.endswith("-record") for y in nc(x)):
            return True
        if i + 1 < len(C):
            Z = nc(C[i + 1])[:2]
            if (cu(C, i) and any(dn(y, O) for y in Z)) or (hm(C, i) and any(y[:1] == "." and dn(y, "." + O) for y in Z)):
                return True
    return False
def es(C):
    if len(C) > 2 and C[0] == "" and im("etc", C[1]):
        for y in nc(C[2])[:2]:
            q = gp(y)
            if y == "ssh" or (q and nm(q, "ssh") >= 2):
                return True
    return False
def jw(d, t):
    C = cc(d + "/" + t)
    if ob(C) or (not t == "ssh" and es(C)):
        return "deny"
    return "own_directory" if ow(C) else None
def mg(a, b):
    return "deny" if "deny" in (a, b) else a or b
def jb(d, p):
    g = None
    if p[:1] not in ("", "/", "~"):
        for t in br(eg(p)) or []:
            g = mg(g, jw(d, t))
    return g
RA = ("rsync", "tar", "bsdtar", "find", "fd", "fdfind", "rg", "ag", "ack", "rgrep", "unzip", "cpio", "pax", "7z", "7za", "7zr", "zip", "tree", "du", "mv", "ln")
def rq(p, f):
    if p in RA:
        return True
    r = "r" in f or "R" in f or "--recursive" in f
    if p == "cp":
        return r or "a" in f or "--archive" in f
    if p in ("ls", "dir", "vdir", "chmod", "chown", "chgrp"):
        return "R" in f or "--recursive" in f
    return r and p in ("grep", "egrep", "fgrep", "zgrep", "scp", "diff", "rm")
def ud(x, D):
    for v in (x, x.split("=")[-1]):
        for t in br(eg(v)) or []:
            if ui(t):
                return True
            r = rp(t)
            if r is not None and any(ui(b + "/" + r) for b in D):
                return True
    return False
def rc(w, D):
    k = any(ui(b) for b in D)
    f = set()
    d = False
    for x in reversed(w):
        if not x[:1] == "-" and rq(x.split("/")[-1], f) and (k or d):
            return True
        if re.match("-[^-]", x):
            f.update(x[1:])
        elif x == "--dereference-recursive":
            f.add("--recursive")
        elif x[:2] == "--":
            f.add(x)
        d = d or ud(x, D)
    return False
DO = ("--directory", "--chdir", "--cd", "--cwd", "--work-tree")
def nz(p):
    r = []
    for j, x in enumerate(p.split("/")):
        if x == "..":
            if r and r[-1] not in ("", "..") and not (len(r) == 1 and r[0][:1] in ("~", "$")):
                r.pop()
            elif not r == [""]:
                r.append(x)
        elif not (x == "." or (x == "" and j > 0)):
            r.append(x)
    return "/".join(r) or ("/" if p[:1] == "/" else ".")
def bs():
    B = [(nz(J), True)] if J is not None else []
    S = []
    v = []
    st = [False, False]
    def en(x, s=False):
        e = br(eg(x))
        if e is None:
            v.append(1)
            return
        for p in e:
            r = rp(p)
            for d in [b + "/" + r for b, k in B] if r is not None else [p]:
                d = nz(d)
                if all(not b == d for b, k in B):
                    if len(B) >= 8:
                        v.append(1)
                        return
                    B.append((d, False))
                    s and S.append(d)
    def nu(x):
        return re.match(r"[0-9]+\Z", x) is not None
    def rd(x):
        if st[1]:
            st[1] = False
            nu(x) or en(x, True)
        elif st[0] and not x[:1] == "-":
            st[0] = False
            en(x)
        elif x.split("/")[-1] in ("cd", "pushd"):
            st[0] = True
        elif x == "-C" or x in DO:
            st[1] = True
        elif x[:2] == "-C":
            nu(x[2:]) or en(x[2:], True)
        elif "=" in x and x.split("=")[0] in DO:
            en(x.split("=", 1)[1], True)
    def ec():
        st[1] = False
        if st[0]:
            st[0] = False
            en("~")
        B[:] = [z for z in B if z[1] or z[0] not in S]
        del S[:]
    return B, v, rd, ec
def dr(s):
    B, v, rd, ec = bs()
    g = None
    for u in re.split(r"[;|&<>()`\n\r]+", s.replace("$(pwd)", "$PWD").replace("`pwd`", "$PWD")):
        w = u.split()
        for x in w:
            for q in (x, x.split("=")[-1]):
                r = rp(q)
                for t in (br(eg(r)) or []) if r is not None else []:
                    for b, k in B:
                        j = jw(b, t)
                        if j == "deny" and k:
                            return j
                        g = mg(g, j and "own_directory")
            rd(x)
        if rc(w, [b for b, k in B]):
            g = mg(g, "own_directory")
        ec()
    return g or ("undecided" if v else None)
def fr(t):
    g = None
    if J is not None:
        for k in ("file_path", "notebook_path", "path"):
            if k in cw:
                g = mg(g, jb(J, cw[k]))
    v = cw.get("path")
    r = J if v is None else J + "/" + v if J is not None and v[:1] not in ("/", "~") else v
    if r is None:
        return g
    if t == "Glob" and "pattern" in cw:
        g = mg(g, jb(r, cw["pattern"]))
    if t == "Grep":
        if ui(r):
            g = mg(g, "own_directory")
        if "glob" in cw:
            g = mg(g, jb(r, cw["glob"]))
    return g
RD = ("cat", "head", "tail", "bat", "nl", "wc", "grep", "egrep", "fgrep", "rg", "ag", "ls", "stat", "file", "diff", "cmp", "jq", "sha256sum", "sha1sum", "sha512sum", "md5sum", "b3sum", "cksum", "readlink", "realpath", "test", "[", "[[", "cd", "pushd", "du", "strings", "tac", "xxd", "od", "hexdump", "base64", "cut", "uniq", "comm", "column", "basename", "dirname", "echo", "printf", "mkdir", "which", "type", "export", "true", ":", "pwd")
RO = ("less", "more", "tree", "sort")
GR = ("status", "diff", "log", "show", "blame", "annotate", "add", "commit", "ls-files", "ls-tree", "grep", "rev-parse", "cat-file", "check-ignore", "describe", "shortlog", "diff-tree", "diff-files", "diff-index", "count-objects")
PW = ("sudo", "doas", "command", "builtin", "exec", "env", "nice", "time", "nohup")
CH = ("mv", "rm", "rmdir", "cp", "ln", "install", "rsync", "tar", "bsdtar", "unzip", "cpio", "7z", "chmod", "chown", "chgrp", "shred", "unlink", "rename", "truncate", "setfacl", "chattr", "dd")
MV = ("cp", "mv", "ln", "install", "rsync")
HV = []
def im(n, x):
    if x == n:
        return True
    q = gp(x)
    return bool(q) and not (n[:1] == "." and not x[:1] == ".") and nm(q, n) >= 0
def hp(C):
    x = C[-1]
    if x == "mimir-hook":
        return True
    q = gp(x)
    n = nm(q, "mimir-hook") if q else -1
    return n >= 4 or (n >= 0 and (C[:-1] in (["", "bin"], ["", "usr", "bin"], ["", "usr", "local", "bin"]) or (len(C) > 2 and im(".local", C[-3]) and hm(C, len(C) - 4))))
def hn(t):
    C = cc(t)
    if not C:
        return 0
    x = C[-1]
    if len(C) > 1:
        if im(".claude", C[-2]) and (im("settings.json", x) or im("settings.local.json", x)):
            return 2
        if im("bin", C[-2]) and hp(C):
            return 2
    if im(".claude", x):
        return 1
    return int(len(C) > 1 and im("bin", x) and im(".local", C[-2]) and hm(C, len(C) - 3))
def hw(x):
    return max([hn(t) for v in (x, x.split("=")[-1]) for t in (br(eg(v)) or [])] or [0])
def pg(w):
    while True:
        w = w[fp(w):]
        if len(w) > 1 and w[0].split("/")[-1] in PW and not w[1][:1] == "-":
            w = w[1:]
        else:
            return w
def qt(w):
    w = pg(w)
    if not w:
        return False
    p = w[0].split("/")[-1]
    a = w[1:]
    def sh(L):
        return any(re.match("-[^-]", x) and any(y in x[1:] for y in L) for x in a)
    def lg(z):
        return any(x.startswith(z) for x in a)
    if p in ("sed", "gsed"):
        return not sh("i") and not lg("--in-place")
    if p == "git":
        i = 0
        while i < len(a) and a[i][:1] == "-":
            i += 2 if a[i] in GV else 1
        return i < len(a) and a[i] in GR and not lg("--output")
    if p == "find":
        return not any(x in ("-delete", "-exec", "-execdir", "-ok", "-okdir", "-fls") or x.startswith("-fprint") for x in a)
    if p in ("fd", "fdfind"):
        return not sh("xX") and not lg("--exec")
    if p in ("python", "python3"):
        return any(a[i] == "-m" and a[i + 1] == "json.tool" for i in range(len(a) - 1)) and sum(not x[:1] == "-" for x in a) <= 2
    if p in RO:
        return not sh("oO") and not lg("--output") and not lg("--log-file")
    return p in RD
def hc(w, n, r=False):
    if r:
        return 2 in n
    b = [x.split("/")[-1] for x in w]
    z = pg(w)
    n = [0 if i == len(w) - len(z) or re.search(r"[ \t\n;|&]", x) else n[i] for i, x in enumerate(w)]
    q = qt(w)
    return (2 in n and not q) or (1 in n and (any(x in CH for x in b) or (not q and z[:1] and z[0].split("/")[-1] in ("find", "fd", "fdfind")))) or (any(x in MV for x in b) and "mimir-hook" in w)
def qs(s):
    r = []
    w = []
    t = ""
    q = ""
    h = g = f = False
    i = 0
    while i < len(s):
        x = s[i]
        i += 1
        if q:
            if x == q:
                q = ""
            elif x == "\\" and q == "\x22" and i < len(s):
                t += s[i]
                i += 1
            else:
                t += x
        elif x in "\x27\x22":
            q = x
            h = True
        elif x == "\\":
            if i < len(s):
                t += s[i]
                i += 1
                h = True
        elif x in " \t;|&<>()\n\r":
            if h or t:
                if not w:
                    f = g
                w.append(t)
                g = False
            t = ""
            h = False
            if w and x not in " \t":
                r.append((w, f))
                w = []
            g = x == ">" or (g and x not in "(;\n\r")
        else:
            t += x
    if h or t:
        if not w:
            f = g
        w.append(t)
    if w:
        r.append((w, f))
    return r
def hf(s, d=0):
    if d > 6:
        HV.append(1)
        return False
    if not d:
        s = s.replace("$(pwd)", "$PWD").replace("`pwd`", "$PWD")
    B, v, rd, ec = bs()
    for w, f in qs(s.replace("`", "\n\x01\n")):
        if hc(w, [hw(x) for x in w], f):
            return True
        for b, k in B:
            if hc(w, [hw(x if rp(x) is None else b + "/" + rp(x)) for x in w], f):
                return True
        for x in w:
            rd(x)
        ec()
        q = qt(w)
        for x in w:
            if re.search(r"[ \t\n;|&]", x) and (not q or "$(" in x or "\x01" in x) and hf(x, d + 1):
                return True
    return False
def gd(x):
    y = x.replace("_", "")
    if y[:2] in ("--", "+-"):
        y = y[:2] + y[2:].replace("-", "")
    return re.search(r"(?:\A|=)GLOBIGNORE\+*(?:=|\Z)", x) is not None or re.match(r"(?i)(?:[-+]-(?:no)?|[-+][a-z]*|(?:no)?)(?:dotglob|globdots)\Z", y) is not None
def g4(s):
    if re.search(r"[*?\[](?:[^\s;|&<>()]*[^\s$;|&<>()])?\([^()\s]*D[^()\s]*\)(?=[\s;|&)<>]|\Z)", s):
        return True
    for u in re.split(r"[;|&<>()`${}\x21\n\r]+", s):
        z = False
        for x in u.split():
            if z and re.match(r"[-+][A-Za-z0-9]*4[A-Za-z0-9]*\Z", x):
                return True
            z = z or x.split("/")[-1] in ("zsh", "set", "setopt", "unsetopt")
    return False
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
    return re.sub(r"\$(?:\{[^}]*(?:\}|\Z)|[A-Za-z_][A-Za-z0-9_]*|[0-9@*\x21]|(?=[\x27\x22]))", "", s)
def eo(m):
    k = m.group(1)
    a = m.group(2).split("|")
    if k in ("@", ""):
        return a[0] if len(a) < 2 else "{" + ",".join(a) + "}"
    return "{," + ",".join(a) + "}" if k == "?" else "*"
EG = re.compile(r"([?*+@\x21]|(?<=[A-Za-z0-9_./~-]))\(([^()]*)\)")
GL = []
def eg(s):
    for n in range(8):
        z = EG.sub(eo, s)
        if z == s:
            return s
        s = z
    if EG.search(s):
        GL.append(1)
    return s
def fm(v):
    return {z for u in (v, jn(v)) for y in (u, dc(u), nv(u), nv(dc(u))) for z in (y, eg(y))}
RK = ("deny", "hidden_glob", "own_directory", "hook_files", "dot_globs", "undecided")
def vd(v, h=False):
    del GL[:]
    del HV[:]
    F = fm(v)
    F |= {th(y) for y in F}
    G = set()
    for s in F:
        if h and hf(s):
            G.add("hook_files")
        s = dq(s)
        w = W(s)
        if re.search("(?i)identityfile|certificatefile", s) or si(w):
            return "deny"
        if rl(w):
            G.add("own_directory")
        if g4(s):
            G.add("dot_globs")
        if h:
            k = dr(s)
            if k == "deny":
                return k
            G.add(k)
        for x in w:
            b = br(x)
            if b is None:
                G.add("undecided")
                continue
            if any(map(gd, b)):
                G.add("dot_globs")
            n = max(map(wd, b))
            if n == 2 or any(wd("/".join(cc(z))) == 2 for z in b):
                return "deny"
            if n == 1:
                G.add("hidden_glob")
            if any(ow(z.split("/")) or ow(cc(z)) for z in b):
                G.add("own_directory")
    if GL or HV:
        G.add("undecided")
    for k in RK:
        if k in G:
            return k
    return None
Q = ("sudo", "doas", "pkexec", "run0", "env", "nice", "ionice", "nohup", "timeout", "command", "builtin", "exec", "time", "xargs", "watch", "stdbuf", "setsid", "flock", "chroot", "strace", "ltrace", "unbuffer", "systemd-run", "nsenter", "unshare", "busybox", "noglob", "nocorrect", "chrt", "taskset", "setpriv", "setarch", "script", "parallel", "fakeroot", "runuser", "dbus-run-session", "xvfb-run", "sg", "su", "toybox", "sshpass", "torsocks", "proxychains", "proxychains4", "tsocks", "firejail", "prlimit", "linux32", "linux64", "chronic", "eatmydata", "faketime", "eval", "ssh", "slogin", "autossh", "mosh")
E = ("sh", "bash", "zsh", "dash", "ksh", "mksh", "ash", "fish", "tcsh")
KW = ("{", "}", "\x21", "if", "then", "else", "elif", "do", "while", "until", "time", "coproc")
GV = ("-C", "-c", "--git-dir", "--work-tree", "--namespace", "--super-prefix", "--config-env", "--attr-source")
IT = ("python", "python3", "perl", "ruby", "node", "nodejs", "php", "lua")
def bn(x):
    return x.split("/")[-1]
def fp(w):
    t = False
    for i, x in enumerate(w):
        if x in KW or AS.match(x):
            t = x == "time"
        elif not (t and x in ("-p", "--")):
            return i
    return len(w)
def wr(p, a):
    return p in Q or (p in E and any(re.match("-[A-Za-z0-9]*c", x) for x in a))
def ps(w):
    i = fp(w)
    if i == len(w):
        return
    yield w, i
    p = bn(w[i])
    if wr(p, w[i + 1:]):
        for j in range(i + 1, len(w)):
            if not w[j][:1] == "-":
                yield w, j
    if p == "find":
        for j in range(i + 1, len(w) - 1):
            if w[j] in ("-exec", "-execdir", "-ok", "-okdir"):
                yield w, j + 1
                if wr(bn(w[j + 1]), w[j + 2:]):
                    for k in range(j + 2, len(w)):
                        yield w, k
def ha(n, a):
    if n == "@deleted_ref":
        return any(x[:1] == ":" and len(x) > 1 for x in a)
    for x in a:
        if x == n:
            return True
        if n[-1:] == "*":
            if x.startswith(n[:-1]):
                return True
        elif len(n) == 2 and n[0] == "-" and n[1] not in "-":
            if x[:1] == "-" and not x[:2] == "--" and n[1] in x:
                return True
        elif n[:2] == "--" and x[:2] == "--" and len(x) > 2 and (n.startswith(x.split("=")[0]) or x.startswith(n + "=")):
            return True
    return False
def nb(r, w, j):
    p = bn(w[j])
    if not (p.startswith(r[0][:-1]) if r[0][-1:] == "*" else p == r[0]):
        return False
    a = w[j + 1:] if len(r) > 1 else []
    r = r[1:]
    if p == "git" and r:
        i = 0
        while i < len(a) and a[i][:1] == "-":
            i += 2 if a[i] in GV else 1
        if i >= len(a) or not a[i] == r[0]:
            return False
        a = a[i + 1:]
        r = r[1:]
    return all(ha(n, a) for n in r)
QV = ("timeout", "flock", "chroot", "sg", "setarch")
def rs(w, it=False):
    n = len(w)
    R = [False] * (n + 1)
    P = [n] * (n + 1)
    C = [False] * (n + 1)
    for i in range(n - 1, -1, -1):
        x = w[i]
        C[i] = C[i + 1] or re.match(r"-[A-Za-z0-9]*c", x) is not None
        P[i] = P[i + 1] if x in KW or AS.match(x) or (x in ("-p", "--") and i and w[i - 1] == "time") else i
        k = P[i]
        if k == n:
            continue
        p = bn(w[k])
        if p in ("source", ".") or (p in E and not C[k + 1]) or (it and p in IT and all(y == "-" or re.match(r"-[^ceEmnpr]+\Z", y) for y in w[k + 1:])):
            R[i] = True
        elif p in Q or p in E:
            v = int(p in QV)
            o = False
            for j in range(k + 1, n):
                y = w[j]
                if y[:1] == "-":
                    o = True
                elif R[j]:
                    R[i] = True
                    break
                elif re.match(r"[A-Za-z_][A-Za-z0-9_]*=", y):
                    break
                elif o or y[:1] in N:
                    o = False
                elif v:
                    v -= 1
                else:
                    break
    return R[0]
def lb(v):
    f = set()
    for u in (v, jn(v)):
        f.update((u, dc(u), nv(u), nv(dc(u))))
    f |= {z.replace(",", " ") for z in f if "{" in z}
    for s in f:
        s = dq(s)
        m = ["@pipe_to_shell"] in B
        h = m and ("<(" in s or "<<" in s)
        for g in re.finditer(r"(\|&?)?([^;|&<>()`$\x7b\x7d\x21\n\r]+)", re.sub(r"(\|&?)(?:\s*[(\x7b])+", r"\1", RX.sub(" ", s.replace("||", ";")))):
            w = g.group(2).split()
            if not w:
                continue
            if m and ((g.group(1) and rs(w, True)) or (h and rs(w))):
                return True
            if any(nb(r, u, j) for u, j in ps(w) for r in B):
                return True
    return False
def off(t):
    if J is not None and dp(J):
        return "deny"
    r = [vd(v, t == "Bash") for v in c.values()] + [fr(t), "hook_files" if t in ("Edit", "Write", "MultiEdit", "NotebookEdit") and any(hw(v) == 2 for v in list(c.values()) + list(cw.values())) else None]
    X = {"u": False, "b": False, "c": 0}
    if t == "Bash":
        sj(c.get("command", ""), X)
    if B is not None and t == "Bash" and (X["b"] or lb(c.get("command", ""))):
        return "deny" if "deny" in r else "bar"
    if X["u"] and B is not None and "deny" not in r:
        return "program_unreadable"
    for k in RK:
        if k in r:
            return k
    if X["u"] and not A:
        return "program_unreadable"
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
TL = any(len(v.encode("utf-8")) > 16384 for v in c.values())
def hl():
    try:
        r, w = os.pipe()
        k = os.fork()
    except OSError:
        return []
    if not k:
        try:
            h = pwd.getpwuid(os.getuid()).pw_dir
            os.write(w, "\0".join(dict.fromkeys((h, os.path.realpath(h)))).encode("utf-8", "surrogateescape"))
        finally:
            os._exit(0)
    d = b""
    try:
        os.close(w)
        if select.select([r], [], [], 0.3)[0]:
            d = os.read(r, 16384)
        os.kill(k, 9)
        os.waitpid(k, 0)
    except OSError:
        pass
    return [x for x in d.decode("utf-8", "replace").split("\0") if pk(x) and len(x) > 1]
if o == "undecided":
    HM = hl()
cw = {k: th(v) for k, v in c.items()}
Jw = e.get("cwd")
Jb = Jw is not None and not pk(Jw)
Jw = None if Jb else Jw
J = None if Jw is None else th(Jw)
if o == "undecided":
    o = "too_long" if TL else off(t)
Jb and fail("unreadable")
p or (fail if hs() else away)("mimir_unreachable")
M = os.environ.get("MIMIR_PANE_MARK", "")
def ak(l):
    s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    s.settimeout(2.5)
    x = s.connect_ex(p)
    x == 0 or (away if x in (errno.ENOENT, errno.ECONNREFUSED) else fail)("mimir_unreachable")
    s.sendall(l)
    s.shutdown(socket.SHUT_WR)
    return s.makefile("rb").readline(64)
k = {"tool_name": t, "tool_input": c}
l = (json.dumps({"v": 1, "mark": M, "check": k}) + "\n").encode()
len(l) <= 65537 or fail("too_long")
n = dict(k)
if Jw is not None:
    n["cwd"] = Jw
if HM:
    n["home"] = HM
a = None
if len(n) > 2:
    z = (json.dumps({"v": 2, "mark": M, "check": n}) + "\n").encode()
    if len(z) <= 65537:
        a = ak(z)
        if a in (b"ask unreadable\n", b"ask newer\n"):
            a = None
if a is None:
    a = ak(l)
o == "deny" and say("deny", "ssh_files")
o == "bar" and say("deny", "bar")
B is not None and o in ("program_unreadable", "too_long") and say("deny", o)
a or fail("mimir_unreadable")
if a == b"none\n":
    none() if o in (None, "variables") or B is not None and A and o == "undecided" else fail("undecided")
w = a.decode("ascii", "replace").rstrip("\n").split(" ")
(a.endswith(b"\n") and len(w) == 2 and w[0] in ("deny", "ask") and 0 < len(w[1]) <= 32 and all(x in "abcdefghijklmnopqrstuvwxyz_" for x in w[1])) or say("ask", "mimir_unreadable")
say(w[0], w[1])
