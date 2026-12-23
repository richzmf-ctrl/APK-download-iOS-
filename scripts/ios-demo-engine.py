#!/usr/bin/env python3
"""Start the real engine for iOS tests and screenshots; optionally run a genuine Vanilla server.

usage: ios-demo-engine.py <data dir> [minecraft version]
Prints nothing sensitive: pairing links are written to <data dir>/link-<n>. Starting a server
writes eula=true, which accepts https://aka.ms/MinecraftEULA for this throwaway test server.
"""
import os, sys
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "tests"))
import acceptance as t

data = sys.argv[1]
os.makedirs(data, exist_ok=True)
e = t.Engine(data).start()
c = e.pair()
if len(sys.argv) > 2:
    a, _ = t.create(c, "New Beginnings", "vanilla", sys.argv[2], heap=1536)
    t.create(c, "ZMF Omniverse", "fabric", sys.argv[2], start=False)
    t.wait_state(c, a, "running")
    t.mapped(c, a)
for i in range(3):
    with open(os.path.join(data, f"link-{i}"), "w") as f:
        q = e.link("owner")
        f.write(f"zmfhosting://pair?host=127.0.0.1&port={t.PORT}&code={q['code']}&fp={q['fp']}")
print("engine ready", flush=True)
# The engine keeps running after this script; the job ends it.
