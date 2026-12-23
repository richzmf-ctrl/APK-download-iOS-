#!/usr/bin/env python3
"""Acceptance tests: drive the real engine over its API with genuine Minecraft servers.

  acceptance.py offline                     API, pairing, roles, limits (no internet)
  acceptance.py dual                        two servers at once, map, tracking, backups, recovery
  acceptance.py platform <software> <ver>   install, start, ping and stop one server ("latest" allowed)
  acceptance.py service <engine.exe>        engine already running as a Windows service

Starting a server writes eula=true: running these tests means accepting the Minecraft EULA.
Standard library only. Results go to $GITHUB_STEP_SUMMARY when it is set.
"""
import hashlib, http.client, io, json, os, shutil, signal, socket, ssl, struct, subprocess, sys, tempfile, threading, time, traceback, urllib.parse, zipfile, zlib

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
EXE = os.environ.get("ZMF_ENGINE") or os.path.join(ROOT, "target", os.environ.get("ZMF_PROFILE", "release"), "zmf-engine" + (".exe" if os.name == "nt" else ""))
PORT = 18443
results = []
CURRENT = None


class ApiError(Exception):
    def __init__(self, code, msg):
        super().__init__(f"HTTP {code}: {msg}")
        self.code, self.msg = code, msg


class Client:
    def __init__(self, port, fp, token=None):
        self.port, self.fp, self.token = port, fp, token

    def raw(self, method, path, body=None, headers=None, timeout=300):
        ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
        ctx.check_hostname, ctx.verify_mode = False, ssl.CERT_NONE
        c = http.client.HTTPSConnection("127.0.0.1", self.port, context=ctx, timeout=timeout)
        c.connect()
        # Pin the certificate exactly as the iOS app does.
        got = hashlib.sha256(c.sock.getpeercert(True)).hexdigest()
        assert got == self.fp, "certificate fingerprint mismatch"
        h = dict(headers or {})
        if self.token:
            h["Authorization"] = "Bearer " + self.token
        if isinstance(body, (dict, list)):
            body, h["Content-Type"] = json.dumps(body), "application/json"
        c.request(method, "/api/v1" + path, body=body, headers=h)
        r = c.getresponse()
        data = r.read()
        c.close()
        if r.status >= 400:
            try:
                msg = json.loads(data)["error"]
            except Exception:
                msg = data[:200].decode("utf8", "replace")
            raise ApiError(r.status, msg)
        return data, r.headers

    def __call__(self, method, path, body=None, **k):
        return json.loads(self.raw(method, path, body, **k)[0])


class Engine:
    def __init__(self, data=None):
        self.data = data or tempfile.mkdtemp(prefix="zmf-")
        self.proc = None

    def start(self):
        global CURRENT
        CURRENT = self
        db = os.path.join(self.data, "engine.db")
        if not os.path.exists(db):
            self.link("owner")  # creates the database
            import sqlite3
            c = sqlite3.connect(db)
            c.execute("INSERT INTO docs VALUES('settings','engine',?)", [json.dumps({"api_port": PORT, "bind": "127.0.0.1", "community_enabled": True, "community_port": PORT + 1})])
            c.commit(); c.close()
        self.proc = subprocess.Popen([EXE, "--data", self.data, "run"], stdout=open(os.path.join(self.data, "out.log"), "ab"), stderr=subprocess.STDOUT)
        for _ in range(100):
            with socket.socket() as s:
                if s.connect_ex(("127.0.0.1", PORT)) == 0:
                    return self
            assert self.proc.poll() is None, "engine exited: " + open(os.path.join(self.data, "out.log")).read()[-2000:]
            time.sleep(0.1)
        raise AssertionError("engine did not start")

    def link(self, role):
        l = subprocess.check_output([EXE, "--data", self.data, "pair", "--role", role, "--link"], text=True).strip()
        return dict(urllib.parse.parse_qsl(urllib.parse.urlparse(l).query))

    def pair(self, role="owner"):
        q = self.link(role)
        c = Client(PORT, q["fp"])
        c.token = c("POST", "/pair", {"code": q["code"], "device": "test " + role})["token"]
        return c

    def stop(self, hard=False):
        if self.proc and self.proc.poll() is None:
            self.proc.send_signal(signal.SIGKILL if hard and os.name != "nt" else signal.SIGTERM)
            self.proc.wait(180)

    def java_pids(self):
        out = subprocess.run(["ps", "-eo", "pid,args"], capture_output=True, text=True).stdout
        return [int(l.split()[0]) for l in out.splitlines() if "nogui" in l and "-Xmx" in l]


def check(name):
    def deco(f):
        def run(*a, **k):
            t = time.time()
            try:
                note = f(*a, **k)
                results.append((name, "PASS", note or "", time.time() - t))
                print(f"PASS  {name}  {note or ''}", flush=True)
                return True
            except Exception as e:
                results.append((name, "FAIL", str(e)[:300], time.time() - t))
                print(f"FAIL  {name}\n{traceback.format_exc()}", flush=True)
                # Annotations stay readable even where job logs are not.
                print(f"::error title={name}::{str(e)[:300]}".replace("\n", " "), flush=True)
                return False
        return run
    return deco


def refused(code, f, *a, **k):
    try:
        f(*a, **k)
    except ApiError as e:
        assert e.code == code, f"expected {code}, got {e}"
        return e.msg
    raise AssertionError(f"expected HTTP {code}, but it succeeded")


def wait(f, secs, what):
    end = time.time() + secs
    while time.time() < end:
        v = f()
        if v:
            return v
        time.sleep(1)
    raise AssertionError(f"timed out after {secs}s waiting for {what}")


def console(c, sid, n=25):
    return "\n".join(l["text"] for l in c("GET", f"/servers/{sid}/console")[-n:])


def wait_state(c, sid, want, secs=420):
    def f():
        s = c("GET", f"/servers/{sid}")
        if s["state"] == want:
            return s
        if s["state"] in ("crashed", "install_failed", "installfailed") and want != s["state"]:
            raise AssertionError(f"{s['state']}: {s['error']}\n{console(c, sid)}")
    try:
        return wait(f, secs, f"state {want}")
    except AssertionError as e:
        if "timed out" in str(e):
            raise AssertionError(f"{e}\n{console(c, sid)}")
        raise


def ping(port):
    """Server List Ping. Minecraft hangs up on it until its first tick after "Done"."""
    for i in range(10):
        try:
            return ping_once(port)
        except (IndexError, OSError):
            if i == 9:
                raise
            time.sleep(1)


def ping_once(port):
    """Independent of the engine's own implementation."""
    def vi(n):
        o = b""
        n &= 0xffffffff
        while True:
            b = n & 0x7f; n >>= 7
            o += bytes([b | (0x80 if n else 0)])
            if not n: return o
    with socket.create_connection(("127.0.0.1", port), 10) as s:
        body = b"\0" + vi(-1) + vi(9) + b"127.0.0.1" + struct.pack(">H", port) + b"\1"
        s.sendall(vi(len(body)) + body + b"\1\0")
        f = s.makefile("rb")
        def rv():
            v = i = 0
            while True:
                b = f.read(1)[0]; v |= (b & 0x7f) << i; i += 7
                if not b & 0x80: return v
        rv(); assert rv() == 0
        return json.loads(f.read(rv()))


class Joiner(threading.Thread):
    """A minimal player: speaks the login and configuration phases (stable since 1.20.5) of any
    newer protocol and then stands still. Minecraft drops it after 15-30 s without keep-alives."""
    def __init__(self, port, name, packs=7):
        super().__init__(daemon=True)
        self.packs = packs
        self.port, self.pname, self.log, self.playing = port, name, [], False
        self.proto = ping(port)["version"]["protocol"]

    def run(self):
        try:
            self.go()
        except Exception as e:
            self.log.append(repr(e))

    def go(self):
        def vi(n):
            o = b""; n &= 0xffffffff
            while True:
                b = n & 0x7f; n >>= 7; o += bytes([b | (0x80 if n else 0)])
                if not n: return o
        s = socket.create_connection(("127.0.0.1", self.port), 30); f = s.makefile("rb")
        comp = -1
        def rv(f=f):
            v = i = 0
            while True:
                b = f.read(1)
                if not b: raise EOFError("connection closed by the server")
                v |= (b[0] & 0x7f) << i; i += 7
                if b[0] < 128: return v
        def send(pid, body=b""):
            d = vi(pid) + body
            if comp >= 0: d = vi(0) + d if len(d) < comp else vi(len(d)) + zlib.compress(d)
            s.sendall(vi(len(d)) + d)
        def recv():
            d = f.read(rv())
            if comp >= 0:
                b = io.BytesIO(d); n = rv(b); d = b.read()
                if n: d = zlib.decompress(d)
            b = io.BytesIO(d); return rv(b), b.read()
        st = lambda t: vi(len(t.encode())) + t.encode()
        md = bytearray(hashlib.md5(("OfflinePlayer:" + self.pname).encode()).digest())
        md[6] = md[6] & 0x0f | 0x30; md[8] = md[8] & 0x3f | 0x80
        send(0, vi(self.proto) + st("127.0.0.1") + struct.pack(">H", self.port) + vi(2))
        send(0, st(self.pname) + bytes(md))
        while True:  # login
            pid, d = recv()
            self.log.append(f"login {pid} {d[:120]!r}")
            if pid == 3: comp = rv(io.BytesIO(d))
            elif pid == 2: send(3); break
            else: raise ValueError("login refused")
        send(0, st("en_us") + b"\x05" + vi(0) + b"\1\x7f" + vi(1) + b"\0\1" + vi(0))
        while True:  # configuration
            pid, d = recv()
            self.log.append(f"config {pid} {len(d)}")
            if pid == 2: raise ValueError(f"disconnected: {d[:300]!r}")
            if pid == 3: send(3); break
            if pid == 4: send(4, d)
            if pid == 5: send(5, d)
            # The known-packs offer is recognised by content, since its number moved in 26.x.
            # Answer that no built-in data packs are known: the server then sends everything.
            if len(d) < 200 and b"\x09minecraft\x04core" in d: send(self.packs, vi(0))
        self.playing = True
        while recv(): pass


def create(c, name, sw, ver, heap=1536, start=True, props=None, **k):
    p = {"view-distance": "5", "spawn-protection": "0", **(props or {})}
    s = c("POST", "/servers", {"name": name, "software": sw, "mc_version": ver, "accept_eula": True, "start_after_install": start,
                               "resources": {"min_heap_mb": 512, "max_heap_mb": heap}, "properties": p, **k})
    return s["config"]["id"], s["config"]["port"]


def shape(b):
    """Outline of a binary NBT document, to see at once when a new release changes its format."""
    f = io.BytesIO(b)
    n = lambda fmt: struct.unpack(">" + fmt, f.read(struct.calcsize(fmt)))[0]
    def val(t, d):
        if t in (1, 2, 3, 4, 5, 6): return n("bhiqfd"[t - 1])
        if t == 8: return f.read(n("H")).decode("utf8", "replace")
        if t in (7, 11, 12):
            k = n("i"); f.read(k * {7: 1, 11: 4, 12: 8}[t]); return f"{'bytes' if t == 7 else 'ints' if t == 11 else 'longs'}[{k}]"
        if t == 9:
            e, k = n("b"), n("i"); v = [val(e, d + 1) for _ in range(k)]; return [k, v[len(v) // 3]] if v else []
        o = {}
        while (e := n("b")):
            k = f.read(n("H")).decode(); o[k] = val(e, d + 1)
        return o
    t = n("b"); f.read(n("H"))
    return val(t, 0)


def inspect_region(c, s):
    """Why was nothing drawn? Describe the region files and one of their chunks."""
    root = os.path.join(CURRENT.data, "servers", s, "server")
    out = []
    for d, _, fs in os.walk(root):
        for f in fs:
            if f.endswith(".mca") and os.path.basename(d) == "region":
                b = open(os.path.join(d, f), "rb").read()
                locs = [struct.unpack(">I", b[i:i + 4])[0] >> 8 for i in range(0, 4096, 4)] if len(b) >= 8192 else []
                used = [o for o in locs if o]
                out.append(f"{os.path.relpath(d, root)}/{f}: {len(b)} bytes, {len(used)} chunks")
                states = {}
                for o in used:
                    ln, kind = struct.unpack(">IB", b[o * 4096:o * 4096 + 5]); raw = b[o * 4096 + 5:o * 4096 + 4 + ln]
                    try:
                        x = shape(zlib.decompress(raw) if kind == 2 else raw)
                        st = str(x.get("Status", x.get("status", "?"))); states[st] = states.get(st, 0) + 1
                        if states[st] == 1: sample = x
                    except Exception as e:
                        states[f"compression {kind}: {e!r}"[:80]] = states.get(f"compression {kind}: {e!r}"[:80], 0) + 1
                out.append(f"  {states}")
                if used and "sample" in dir(): out.append("  " + json.dumps(sample, default=str)[:1800])
    return "\n".join(out[:12])


def mapped(c, s, secs=150):
    """Wait for a rendered overworld. Since 1.20.5 Minecraft generates hardly any terrain until
    somebody joins, so ask the game itself to load the area around spawn."""
    end, i = time.time() + secs, 0
    while time.time() < end:
        m = c("GET", f"/servers/{s}/map")
        d = next((d for d in m["dimensions"] if d["key"] == "overworld"), None)
        if d and d["chunks"] > 100 and not d["pending"]:
            return m
        if i == 0 and (not d or d["chunks"] <= 100):
            x, _, z = m["world"]["spawn"] or (0, 0, 0)
            c("POST", f"/servers/{s}/command", {"command": f"forceload add {x - 112} {z - 112} {x + 127} {z + 127}"})
        if i % 10 == 0:
            c("POST", f"/servers/{s}/action", {"action": "save"})
            c("POST", f"/servers/{s}/map/refresh")
        i += 1
        time.sleep(1)
    raise AssertionError(f"no complete map after {secs}s: {json.dumps(m)[:600]}\n{inspect_region(c, s)}")


def png(b):
    """Decode an 8-bit RGBA PNG into (w, h, pixel(x, y))."""
    assert b[:8] == b"\x89PNG\r\n\x1a\n"
    i, idat = 8, b""
    while i < len(b):
        n, t = struct.unpack(">I4s", b[i:i + 8]); d = b[i + 8:i + 8 + n]; i += 12 + n
        if t == b"IHDR": w, h, depth, ct = struct.unpack(">IIBB", d[:10]); assert (depth, ct) == (8, 6)
        if t == b"IDAT": idat += d
    raw, st, rows, prev = zlib.decompress(idat), w * 4, [], bytes(w * 4)
    for y in range(h):
        f, line = raw[y * (st + 1)], bytearray(raw[y * (st + 1) + 1:(y + 1) * (st + 1)])
        for x in range(st):
            a = line[x - 4] if x >= 4 else 0; u = prev[x]; ul = prev[x - 4] if x >= 4 else 0
            if f == 1: line[x] = (line[x] + a) & 255
            elif f == 2: line[x] = (line[x] + u) & 255
            elif f == 3: line[x] = (line[x] + (a + u) // 2) & 255
            elif f == 4:
                q = a + u - ul; pa, pb, pc = abs(q - a), abs(q - u), abs(q - ul)
                line[x] = (line[x] + (a if pa <= pb and pa <= pc else u if pb <= pc else ul)) & 255
        rows.append(bytes(line)); prev = rows[-1]
    return w, h, lambda x, y: tuple(rows[y][x * 4:x * 4 + 4])


# ---------------------------------------------------------------- offline

def offline():
    e = Engine().start()
    owner = e.pair()

    @check("22a Pairing codes work once; wrong codes and missing tokens are refused")
    def t():
        q = e.link("admin")
        c = Client(PORT, q["fp"])
        refused(401, c, "GET", "/status")
        c("POST", "/pair", {"code": q["code"], "device": "a"})
        refused(401, c, "POST", "/pair", {"code": q["code"], "device": "b"})
        assert owner("GET", "/me")["role"] == "owner"
    t()

    @check("22b Roles are enforced on every kind of endpoint")
    def t():
        ro, mod, adm = e.pair("readonly"), e.pair("moderator"), e.pair("admin")
        for c in (ro, mod, adm):
            refused(403, c, "GET", "/devices")
            refused(403, c, "POST", "/pairing-codes", {"role": "owner"})
            refused(403, c, "PUT", "/settings", {"api_port": 1})
            refused(403, c, "GET", "/audit")
        for c in (ro, mod):
            refused(403, c, "POST", "/servers", {"name": "x", "software": "vanilla", "mc_version": "1.21", "accept_eula": True})
            for m, p, b in [("GET", "/files", None), ("GET", "/files/content?path=eula.txt", None), ("POST", "/command", {"command": "op x"}), ("POST", "/action", {"action": "stop"}), ("GET", "/properties", None), ("POST", "/content", {"provider": "modrinth", "project": "x"})]:
                refused(403, c, m, "/servers/none" + p, b)
        for p in ("/console", "/players", "/backups", "/applications"):
            refused(403, ro, "GET", "/servers/none" + p)
        assert ro("GET", "/servers") == []
    t()

    @check("22c A revoked device loses access immediately")
    def t():
        c = e.pair("admin")
        owner("DELETE", "/devices/" + c("GET", "/me")["id"])
        refused(401, c, "GET", "/status")
    t()

    @check("22d Changes are recorded in the audit log")
    def t():
        a = owner("GET", "/audit")
        assert any(x["action"].startswith("DELETE /devices/") and x["actor"] == "test owner" for x in a)
        assert any(x["action"] == "PAIR refused" for x in a)
    t()

    @check("22e The community port exposes no management API")
    def t():
        c = http.client.HTTPConnection("127.0.0.1", PORT + 1)
        for p in ("/api/v1/status", "/api/v1/info", "/join/guess"):
            c.request("GET", p); r = c.getresponse(); r.read()
            assert r.status == 404, p
    t()

    @check("23a Impossible requests are refused with a reason")
    def t():
        base = {"name": "x", "software": "vanilla", "mc_version": "1.21"}
        assert "EULA" in refused(400, owner, "POST", "/servers", base)
        assert "memory" in refused(400, owner, "POST", "/servers", {**base, "accept_eula": True, "resources": {"max_heap_mb": 100}})
        assert "not allowed" in refused(400, owner, "POST", "/servers", {**base, "accept_eula": True, "resources": {"extra_jvm_args": ["-javaagent:x.jar"]}})
        assert "online-mode" in refused(400, owner, "POST", "/servers", {**base, "accept_eula": True, "properties": {"online-mode": "maybe"}})
    t()

    @check("22f Repeated guessing is blocked")
    def t():
        c = Client(PORT, owner.fp)
        for _ in range(12):
            try:
                c("POST", "/pair", {"code": "AAAAAAAAAA", "device": "guess"})
            except ApiError as x:
                last = x.code
        assert last == 429
    t()
    e.stop()


# ---------------------------------------------------------------- dual

def dual():
    e = Engine().start()
    c = e.pair()
    rel = [v["id"] for v in c("GET", "/versions?software=vanilla")]
    newest, S = rel[0], {}

    @check("4 Version manifest covers 1.12 to the newest release")
    def t():
        assert rel[-1] == "1.12" and "1.12.2" in rel and "1.21" in rel, rel[-3:]
        return f"{len(rel)} releases, newest {newest}, 26.4.1 {'listed' if '26.4.1' in rel else 'NOT published by Mojang'}"
    t()

    @check(f"1+9 Create a genuine Vanilla server on the newest release")
    def t():
        S["a"], S["pa"] = create(c, "New Beginnings", "vanilla", newest, gamerules={"keepInventory": "true"}, world_border=2000)
        wait_state(c, S["a"], "running")
        return ping(S["pa"])["version"]["name"]
    if not t():
        return e.stop()

    @check("2+3+8 A second, independent server (1.12.2) runs at the same time")
    def t():
        S["b"], S["pb"] = create(c, "ZMF Omniverse", "vanilla", "1.12.2")
        assert S["pa"] != S["pb"]
        wait_state(c, S["b"], "running")
        a, b = ping(S["pa"]), ping(S["pb"])
        assert b["version"]["name"] == "1.12.2" and a["version"]["name"] == newest
        assert c("GET", "/status")["active"] == 2
        return f"ports {S['pa']} and {S['pb']}"
    t()

    @check("3b A third simultaneous server is refused")
    def t():
        s, _ = create(c, "Third", "vanilla", "1.21.4", start=False)
        wait_state(c, s, "stopped")
        assert "two servers" in refused(400, c, "POST", f"/servers/{s}/action", {"action": "start"})
        S["c"] = s
    t()

    @check("7c Both servers keep running with no client connected")
    def t():
        time.sleep(15)  # nothing is polling the API here
        assert ping(S["pa"]) and ping(S["pb"])
        return "stands in for tests 5 and 6: the engine does not depend on the phone"
    t()

    @check("6 First-run game rule and world border commands were accepted")
    def t():
        log = console(c, S["a"], 200)
        assert "Unknown" not in log and "Incorrect argument" not in log, log
        assert "keep" in log.lower()
        assert "2000" in log or "border" in log.lower()
    t()

    for k, label in (("a", newest), ("b", "1.12.2")):
        @check(f"14 Real terrain is rendered without a mod or plugin ({label})")
        def t():
            m = mapped(c, S[k])
            d = m["dimensions"][0]
            sp = m["world"]["spawn"]
            assert sp, f"no spawn in level.dat: {m['world']}"
            x, z = sp[0] >> 9, sp[2] >> 9
            w, h, px = png(c.raw("GET", f"/servers/{S[k]}/map/overworld/tile/0/{x}/{z}")[0])
            seen = {px(i, j)[:3] for i in range(0, w, 3) for j in range(0, h, 3) if px(i, j)[3]}
            assert len(seen) > 20, f"only {len(seen)} colours"
            mesh = c.raw("GET", f"/servers/{S[k]}/map/overworld/mesh/0/{sp[0] >> 6}/{sp[2] >> 6}")[0]
            assert mesh[:4] == b"ZMF1" and struct.unpack("<I", mesh[4:8])[0] > 100
            assert c.raw("GET", f"/servers/{S[k]}/map/overworld/mesh/2/{sp[0] >> 8}/{sp[2] >> 8}")[0][:4] == b"ZMF1"
            png(c.raw("GET", f"/servers/{S[k]}/map/overworld/globe")[0])
            S["spawn" + k] = sp
            os.makedirs("artifacts", exist_ok=True)
            open(f"artifacts/map-{label}.png", "wb").write(c.raw("GET", f"/servers/{S[k]}/map/overworld/tile/0/{x}/{z}")[0])
            open(f"artifacts/globe-{label}.png", "wb").write(c.raw("GET", f"/servers/{S[k]}/map/overworld/globe")[0])
            return f"{d['chunks']} chunks, {len(seen)} colours; border {m['world']['border_size']}; unsupported blocks: {m['unknown_blocks'] or 'none'}"
        t()

    @check("17 A changed chunk is redrawn after the world is saved")
    def t():
        s, sp = S["b"], S["spawnb"]
        x, z = (sp[0] & ~15) + 2, (sp[2] & ~15) + 2
        c("POST", f"/servers/{s}/command", {"command": f"fill {x} 200 {z} {x+9} 200 {z+9} minecraft:redstone_block"})
        time.sleep(1)
        c("POST", f"/servers/{s}/action", {"action": "save"})
        c("POST", f"/servers/{s}/map/refresh")
        def red():
            _, _, px = png(c.raw("GET", f"/servers/{s}/map/overworld/tile/0/{x >> 9}/{z >> 9}")[0])
            r, g, b, a = px((x + 5) & 511, (z + 5) & 511)
            return a and r > 120 and g < 60 and b < 60
        wait(red, 60, "the new blocks on the map")
    t()

    @check("20 Stopping one server does not interrupt the other")
    def t():
        c("POST", f"/servers/{S['b']}/action", {"action": "stop"})
        wait_state(c, S["b"], "stopped", 120)
        assert ping(S["pa"])["version"]["name"] == newest
        assert c("GET", f"/servers/{S['a']}")["state"] == "running"
    t()

    @check("19 Back up a running server, change it, and restore")
    def t():
        s = S["a"]
        files = lambda: c("GET", f"/servers/{s}/files?path=world")
        assert files()
        c("POST", f"/servers/{s}/backups", {"note": "test"})
        b = wait(lambda: c("GET", f"/servers/{s}/backups"), 120, "the backup")[0]
        c("POST", f"/servers/{s}/backups/{b['id']}/verify")
        assert "stop the server" in refused(400, c, "POST", f"/servers/{s}/backups/{b['id']}/restore")
        c("POST", f"/servers/{s}/action", {"action": "stop"})
        wait_state(c, s, "stopped", 120)
        c.raw("PUT", f"/servers/{s}/files/content?path=world/after-backup.txt", b"x")
        r = c("POST", f"/servers/{s}/backups/{b['id']}/restore")
        assert not any(f["name"] == "after-backup.txt" for f in files())
        assert os.path.exists(os.path.join(r["previous_files"], "world", "after-backup.txt")), "replaced world must be kept"
        assert c("GET", f"/servers/{s}/backups")[0]["id"] == b["id"], "original backup must survive"
        c("POST", f"/servers/{s}/action", {"action": "start"})
        wait_state(c, s, "running")
        return f"{b['files']} files, {b['bytes'] >> 20} MB"
    t()

    @check("18 Nether is discovered and rendered as its own dimension")
    def t():
        s = S["a"]
        c("POST", f"/servers/{s}/command", {"command": "execute in minecraft:the_nether run forceload add 0 0 63 63"})
        def ready():
            c("POST", f"/servers/{s}/action", {"action": "save"})
            c("POST", f"/servers/{s}/map/refresh")
            time.sleep(4)
            return next((d for d in c("GET", f"/servers/{s}/map")["dimensions"] if d["key"] == "the_nether" and d["chunks"] >= 16), None)
        d = wait(ready, 120, "Nether tiles")
        w, h, px = png(c.raw("GET", f"/servers/{s}/map/the_nether/tile/0/0/0")[0])
        cols = {px(i, j)[:3] for i in range(0, 64, 2) for j in range(0, 64, 2)}
        assert len(cols) > 5, "Nether shows only its roof"
        open("artifacts/nether.png", "wb").write(c.raw("GET", f"/servers/{s}/map/the_nether/tile/0/0/0")[0])
        return f"{d['chunks']} chunks"
    t()

    @check("23b File manager confines paths and refuses hostile archives")
    def t():
        s = S["a"]
        for p in ("../../engine.db", "..%2F..%2Fengine.db", "/../x", "world/../../../engine.db"):
            refused(400, c, "GET", f"/servers/{s}/files/content?path={p}")
        z = os.path.join(e.data, "evil.zip")
        with zipfile.ZipFile(z, "w") as f:
            f.writestr("../../pwned.txt", "x")
        c.raw("PUT", f"/servers/{s}/files/content?path=evil.zip", open(z, "rb").read())
        refused(400, c, "POST", f"/servers/{s}/files/op", {"op": "unzip", "path": "evil.zip", "to": "out"})
        assert not os.path.exists(os.path.join(e.data, "servers", "pwned.txt"))
        refused(400, c, "POST", f"/servers/{s}/command", {"command": "say a\nop evil"})
    t()

    @check("4+15 A protocol client joins; its live position matches what the engine reports")
    def t():
        # The test client has no Minecraft account, so only this throwaway server gets offline mode.
        s = S["c"]
        port = c("GET", f"/servers/{s}")["config"]["port"]
        p = c.raw("GET", f"/servers/{s}/files/content?path=server.properties")[0].replace(b"online-mode=true", b"online-mode=false")
        c.raw("PUT", f"/servers/{s}/files/content?path=server.properties", p)
        c("POST", f"/servers/{s}/action", {"action": "start"})
        wait_state(c, s, "running")
        c("POST", f"/servers/{s}/players/action", {"action": "whitelist_add", "player": "ZMFTester"})
        time.sleep(1)
        bot = subprocess.Popen(["node", "bot.js", str(port), "1.21.4", "ZMFTester", "25"], cwd=os.path.join(ROOT, "tests", "bot"), stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
        out = []
        threading.Thread(target=lambda: [out.append(l) for l in bot.stdout], daemon=True).start()
        try:
            wait(lambda: c("GET", f"/servers/{s}")["players"], 40, "the player to join: " + "".join(out)[-500:])
            live = lambda: next((q for q in c("GET", f"/servers/{s}/positions") if q["name"] == "ZMFTester" and q["accuracy"] == "live"), None)
            wait(live, 20, "a live position")
            time.sleep(6)
            q = live()
            mine = [json.loads(l) for l in out if '"pos"' in l][-1]
            assert max(abs(q["x"] - mine["x"]), abs(q["z"] - mine["z"])) < 1.5, (q, mine)
            assert q["dimension"] == "minecraft:overworld" and time.time() * 1000 - q["updated"] < 8000
            assert "has the following entity data" not in console(c, s, 100), "engine queries must stay out of the console"
            c("POST", f"/servers/{s}/command", {"command": "tp ZMFTester ~50 ~ ~"})
            wait(lambda: live()["x"] - q["x"] > 40, 15, "the marker to follow a teleport")
        finally:
            bot.wait(60)
        wait(lambda: not c("GET", f"/servers/{s}")["players"], 20, "the player to leave")
        after = next(q for q in c("GET", f"/servers/{s}/positions") if q["name"] == "ZMFTester")
        assert after["accuracy"] == "last_saved" and not after["online"], after
        d = c("GET", f"/servers/{s}/players/{after['uuid']}")
        assert d["inventory"] is not None and d["sessions"]
        c("POST", f"/servers/{s}/action", {"action": "stop"})
        wait_state(c, s, "stopped", 120)
    t()

    @check("16 A real skin head is fetched and cropped")
    def t():
        w, h, px = png(c.raw("GET", "/heads/069a79f4-44e9-4726-a5be-fca90e38aaf5")[0])  # public account "Notch"
        n = len({px(i, j) for i in range(64) for j in range(64)})
        # Notch's face has five colours; a blank or black square would have one.
        assert (w, h) == (64, 64) and n > 3, f"{w}x{h}, {n} colours"
    t()

    @check("20b Metrics are measured")
    def t():
        m = wait(lambda: next((m for m in reversed(c("GET", f"/servers/{S['a']}/metrics")) if m["mspt"]), None), 60, "tick timing")
        assert m["rss_mb"] > 200
        return f"{m['rss_mb']} MB, {m['mspt']} ms/tick, {m['tps']} TPS"
    t()

    @check("7a A clean engine restart resumes the running server")
    def t():
        e.stop()
        assert not e.java_pids(), "servers must stop with the engine"
        e.start()
        wait_state(c, S["a"], "running")
        assert c("GET", f"/servers/{S['b']}")["state"] == "stopped", "a stopped server stays stopped"
    t()

    @check("7b After the engine is killed, the orphan is ended and the server recovers")
    def t():
        e.stop(hard=True)
        old = e.java_pids()
        assert len(old) == 1, old
        e.start()
        wait_state(c, S["a"], "running")
        now = e.java_pids()
        assert len(now) == 1 and now != old, (old, now)
    t()

    @check("7d A crashed server is restarted automatically")
    def t():
        os.kill(e.java_pids()[0], signal.SIGKILL)
        wait(lambda: c("GET", f"/servers/{S['a']}")["state"] == "crashed", 15, "crash detection")
        wait_state_after_crash = lambda: c("GET", f"/servers/{S['a']}")["state"] == "running"
        wait(wait_state_after_crash, 180, "the automatic restart")
        assert any(x["kind"] == "server_crash" for x in c("GET", "/events"))
    t()

    @check("23c A server that needs more memory than is free is refused")
    def t():
        s, _ = create(c, "Huge", "vanilla", "1.21.4", heap=60000, start=False)
        wait_state(c, s, "stopped")
        assert "not enough memory" in refused(400, c, "POST", f"/servers/{s}/action", {"action": "start"})
        refused(400, c, "DELETE", f"/servers/{s}?confirm=wrong")
        c("DELETE", f"/servers/{s}?confirm=Huge")
        refused(404, c, "GET", f"/servers/{s}")
        assert ping(S["pa"])
    t()

    @check("4b A world cannot be downgraded")
    def t():
        assert "downgraded" in refused(400, c, "POST", f"/servers/{S['c']}/update", {"version": "1.20.6"})
    t()

    @check("17c SMP application reaches the owner and whitelists the player")
    def t():
        f = c("PUT", f"/servers/{S['a']}/form", {"open": True, "questions": ["Why <b>join</b>?"], "rules": "Be kind"})
        h = http.client.HTTPConnection("127.0.0.1", PORT + 1)
        h.request("GET", "/join/" + f["token"]); page = h.getresponse().read().decode()
        assert "&lt;b&gt;" in page and "<b>join" not in page
        h.request("POST", "/join/" + f["token"], urllib.parse.urlencode({"player": "Notch", "q0": "Fun", "rules": "yes"}), {"Content-Type": "application/x-www-form-urlencoded"})
        assert h.getresponse().status == 200
        a = c("GET", f"/servers/{S['a']}/applications")[0]
        assert a["player"] == "Notch" and a["status"] == "pending"
        assert c("POST", f"/servers/{S['a']}/applications/{a['id']}", {"status": "accepted"})["whitelisted"] == "now"
        wait(lambda: any(p["name"] == "Notch" and p["whitelisted"] for p in c("GET", f"/servers/{S['a']}/players")), 20, "the whitelist entry")
    t()
    e.stop()


# ---------------------------------------------------------------- platform

def platform(sw, ver):
    e = Engine().start()
    c = e.pair()
    offered = [v["id"] for v in c("GET", f"/versions?software={sw}")]
    if ver == "latest":
        ver = offered[0]

    @check(f"{sw} {ver}")
    def t():
        assert ver in offered, f"{sw} publishes no build for {ver} (offers {offered[:3]}…{offered[-3:]})"
        s, port = create(c, "Platform", sw, ver, heap=2048)
        wait_state(c, s, "running", 1500)
        v = ping(port)["version"]["name"]
        cfg = c("GET", f"/servers/{s}")["config"]
        note = f"{cfg['loader_version'] or ''} · Java {cfg['java_major']} · reports \"{v}\""
        m = next(x for x in mapped(c, s)["dimensions"] if x["key"] == "overworld")
        unk = c("GET", f"/servers/{s}/map")["unknown_blocks"]
        note += f" · map {m['chunks']} chunks" + (f", unsupported blocks {unk}" if unk else "")
        if os.environ.get("ZMF_JOIN"):
            # A client without a Minecraft account needs offline mode; only this throwaway server gets it.
            c("POST", f"/servers/{s}/action", {"action": "stop"})
            wait_state(c, s, "stopped", 180)
            f = c.raw("GET", f"/servers/{s}/files/content?path=server.properties")[0]
            assert b"online-mode=true" in f, "account verification must be on by default"
            c.raw("PUT", f"/servers/{s}/files/content?path=server.properties", f.replace(b"online-mode=true", b"online-mode=false").replace(b"network-compression-threshold=256", b"network-compression-threshold=-1"))
            c("POST", f"/servers/{s}/action", {"action": "start"})
            wait_state(c, s, "running", 600)
            # (Without accounts, 26.x derives ids from the lower-case name; hence the spelling.)
            # New servers are private: strangers are turned away until they are whitelisted.
            j = Joiner(port, "zmftester"); j.start(); j.join(20)
            assert any("not_whitelisted" in l or "white" in l for l in j.log), j.log[-3:]
            c("POST", f"/servers/{s}/players/action", {"action": "whitelist_add", "player": "zmftester"})
            time.sleep(1)
            for packs in (7, 8, 9):
                j = Joiner(port, "zmftester", packs); j.start()
                for _ in range(8):
                    if j.playing or not j.is_alive(): break
                    time.sleep(1)
                if j.playing: break
                print("join attempt", packs, j.log[-6:], flush=True)
            try:
                wait(lambda: c("GET", f"/servers/{s}")["players"], 25, "the player to join")
                assert "Percentiles: P50" not in console(c, s, 200), "engine queries must stay out of the console"
                wait(lambda: c("GET", f"/servers/{s}")["players"][0]["uuid"], 15, "the player's id")
                live = lambda: next((q for q in c("GET", f"/servers/{s}/positions") if q["accuracy"] == "live"), None)
                q = wait(live, 12, "a live position")
                c("POST", f"/servers/{s}/command", {"command": "tp zmftester ~40 ~ ~"})
                wait(lambda: (live() or q)["x"] - q["x"] > 30, 10, "the marker to follow a teleport")
                c("POST", f"/servers/{s}/command", {"command": "tick query"})
                wait(lambda: "Average time per tick" in console(c, s, 60), 15, "the answer to a typed command")
            except AssertionError as x:
                raise AssertionError(f"{x}\n{j.log[-12:]}\n{console(c, s, 45)}")
            wait(lambda: not c("GET", f"/servers/{s}")["players"], 60, "the player to leave")
            time.sleep(2)
            z = next(z for z in c("GET", f"/servers/{s}/positions") if z["name"] == "zmftester")
            assert z["accuracy"] == "last_saved" and c("GET", f"/servers/{s}/players/{z['uuid']}")["inventory"] is not None, z
            bad = sorted({l["text"][:160] for l in c("GET", f"/servers/{s}/console") if "Exception" in l["text"]})
            if bad: note += f" · server logged {bad[:3]}"
            note += " · a player joined, live position tracked, saved data read"
        c("POST", f"/servers/{s}/action", {"action": "stop"})
        wait_state(c, s, "stopped", 180)
        proj = {"paper": ("plugin", "luckperms"), "fabric": ("mod", "lithium"), "neoforge": ("mod", "lithium")}.get(sw)
        if proj and os.environ.get("ZMF_CONTENT"):
            hits = c("GET", f"/content/search?provider=modrinth&q={proj[1]}&server={s}")
            hit = next(h for h in hits if proj[1] in h["title"].lower())
            got = c("POST", f"/servers/{s}/content", {"provider": "modrinth", "project": hit["id"]})
            c("POST", f"/servers/{s}/action", {"action": "start"})
            wait_state(c, s, "running", 600)
            assert proj[1] in "\n".join(l["text"] for l in c("GET", f"/servers/{s}/console")).lower()
            c("POST", f"/servers/{s}/action", {"action": "stop"})
            wait_state(c, s, "stopped", 180)
            note += f" · installed {', '.join(g['title'] + ' ' + g['release_name'] for g in got)}"
        return note
    t()
    e.stop()


# ---------------------------------------------------------------- windows service

def service(exe):
    q = dict(urllib.parse.parse_qsl(urllib.parse.urlparse(subprocess.check_output([exe, "pair", "--link"], text=True).strip()).query))
    c = Client(int(q["port"]), q["fp"])
    c.token = c("POST", "/pair", {"code": q["code"], "device": "windows test"})["token"]

    @check("Windows service hosts a genuine server under a restricted account")
    def t():
        ver = c("GET", "/versions?software=vanilla")[0]["id"]
        s, port = create(c, "Windows", "vanilla", ver)
        wait_state(c, s, "running", 600)
        v = ping(port)["version"]["name"]
        who = subprocess.run(["powershell", "-c", "(Get-CimInstance Win32_Process -Filter \"name='java.exe'\" | Invoke-CimMethod -MethodName GetOwner).User"], capture_output=True, text=True).stdout.strip()
        assert "ZMFHostingEngine" in who, f"java runs as {who!r}"
        c("POST", f"/servers/{s}/backups", {"note": ""})
        wait(lambda: c("GET", f"/servers/{s}/backups"), 120, "a backup on Windows")
        mapped(c, s)
        subprocess.check_call(["sc.exe", "stop", "ZMFHostingEngine"], stdout=subprocess.DEVNULL)
        wait(lambda: "STOPPED" in subprocess.run(["sc.exe", "query", "ZMFHostingEngine"], capture_output=True, text=True).stdout, 150, "the service to stop")
        assert "java.exe" not in subprocess.run(["tasklist"], capture_output=True, text=True).stdout, "java left running"
        log = open(os.path.join(os.environ["ProgramData"], "ZMF Hosting Engine", "servers", s, "server", "logs", "latest.log"), errors="replace").read()
        assert "All dimensions are saved" in log or "Saving worlds" in log or "Saving chunks" in log, log[-1500:]
        subprocess.check_call(["sc.exe", "start", "ZMFHostingEngine"], stdout=subprocess.DEVNULL)
        time.sleep(5)
        wait_state(c, s, "running", 300)
        c("POST", f"/servers/{s}/action", {"action": "stop"})
        wait_state(c, s, "stopped", 120)
        return f"{v}; survives a service restart"
    t()


if __name__ == "__main__":
    mode, args = sys.argv[1], sys.argv[2:]
    try:
        {"offline": offline, "dual": dual, "platform": platform, "service": service}[mode](*args)
    except Exception:
        results.append((mode, "FAIL", traceback.format_exc()[-300:], 0))
        traceback.print_exc()
    if p := os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(p, "a", encoding="utf8") as f:
            f.write("| Test | Result | Detail | Seconds |\n|---|---|---|---|\n" + "".join(f"| {n} | {r} | {str(d).replace('|', '/').replace(chr(10), ' ')} | {t:.0f} |\n" for n, r, d, t in results))
    bad = [r for r in results if r[1] != "PASS"]
    print(f"\n{len(results) - len(bad)} passed, {len(bad)} failed")
    sys.exit(bool(bad))
