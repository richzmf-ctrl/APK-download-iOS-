#!/usr/bin/env python3
"""How would a genuine server run where Java may not generate machine code, as in an iOS app?

usage: iphone-feasibility.py <vanilla|paper> <version> <java> <label>
Measures start-up, tick time, terrain generation and memory. Writes eula=true for this throwaway server.
"""
import json, os, re, subprocess, sys, tempfile, threading, time, urllib.request

sw, ver, java, label = sys.argv[1:5]
def get(u, raw=False):
    for i in range(4):
        try:
            d = urllib.request.urlopen(urllib.request.Request(u, headers={"User-Agent": "server-feasibility-test/1.0"}), timeout=60).read()
            return d if raw else json.loads(d)
        except Exception:
            if i == 3: raise
            time.sleep(3)
if sw == "vanilla":
    m = get("https://piston-meta.mojang.com/mc/game/version_manifest_v2.json")
    url = get(next(v["url"] for v in m["versions"] if v["id"] == ver))["downloads"]["server"]["url"]
else:
    url = get(f"https://fill.papermc.io/v3/projects/paper/versions/{ver}/builds")[0]["downloads"]["server:default"]["url"]
d = tempfile.mkdtemp(); os.chdir(d)
open("server.jar", "wb").write(get(url, True))
open("eula.txt", "w").write("eula=true\n")
open("server.properties", "w").write("view-distance=6\nsimulation-distance=5\nmax-tick-time=-1\nlevel-seed=1\nserver-ip=127.0.0.1\nwhite-list=true\n")
t0 = time.time()
p = subprocess.Popen([java, "-Xmx2G", "-jar", "server.jar", "nogui"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
out = []
threading.Thread(target=lambda: [out.append((time.time(), l)) for l in p.stdout], daemon=True).start()
def cmd(c): p.stdin.write(c + "\n"); p.stdin.flush()
def until(rx, secs, start=0):
    end = time.time() + secs
    while time.time() < end and p.poll() is None:
        for t, l in out[start:]:
            m = re.search(rx, l)
            if m: return t, m
        time.sleep(.2)
    return None
rss = lambda: int(re.search(r"VmRSS:\s+(\d+)", open(f"/proc/{p.pid}/status").read())[1]) // 1024
r = {"server": f"{sw} {ver}", "java": label}
done = until(r"\]: Done \(", 900)
if not done:
    r["start"] = "did not start within 15 minutes"; print("".join(l for _, l in out[-15:]))
else:
    r["start_seconds"] = round(done[0] - t0)
    modern = tuple(map(int, ver.split("."))) >= (1, 20, 3)
    def tick():
        n = len(out); cmd("tick query"); m = until(r"Average time per tick: ([\d.]+)", 120, n)
        return float(m[1][1]) if m else None
    time.sleep(30)
    if modern:
        r["idle_ms_per_tick"] = tick()
        # What one player with view distance 6 needs around them when arriving somewhere new.
        n = len(out); t = time.time(); cmd("forceload add 1600 1600 1799 1799")
        time.sleep(1); worst = 0
        while time.time() - t < 400:
            k = len(out); cmd("execute if loaded 1600 80 1600 if loaded 1799 80 1799 if loaded 1700 80 1700 run say READY")
            v = tick(); worst = max(worst, v or 0)
            if any("READY" in l for _, l in out[n:]): r["new_area_seconds"] = round(time.time() - t); break
            time.sleep(1)
        r["busy_ms_per_tick"] = worst
    r["memory_mb"] = rss()
p.kill()
print("RESULT " + json.dumps(r))
