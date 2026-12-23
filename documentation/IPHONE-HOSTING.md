# Mode C: hosting on the iPhone itself

**Not included in V0.1.0.** Without JIT it is too slow to play. With JIT it may be possible while the app stays open,
but nothing here has been built or tested on an iPhone.

## Measured without JIT

iOS normally stops apps from generating machine code, which is how Java gets its speed. The workflow *iPhone hosting
feasibility* runs genuine servers on a 64-bit ARM Linux machine, once normally and once with Java's Zero interpreter,
the kind of Java that iOS permits (23 December 2026). An iPhone's processor is faster than that machine, but not by
anything near the gap below.

| Server | Start, normal | Start, no JIT | New area, normal | New area, no JIT |
|---|---|---|---|---|
| Vanilla 1.12.2 | 9 s | 594 s | not measured | not measured |
| Vanilla 1.21.11 | 10 s | 371 s | 10 s | not ready after 400 s |
| Vanilla 26.4.1 | 11 s | 207 s | 6 s | not ready after 400 s |
| Paper 1.21.11 | 16 s | not started after 900 s | 11 s | not measured |

"New area" is generating about 170 chunks. A server has 50 ms per tick; Vanilla 26.4.1 without JIT took up to 2,782 ms.

## What remains with JIT

- A helper app has to enable JIT each time, and iOS updates can break that. Setting it up may need a computer.
- iOS suspends an app soon after it leaves the screen, so the server stops when the phone is locked or another app opens.
  Audio, location and VPN background modes are not misused to prevent this.
- iOS ends apps that use too much memory. Normal servers used 0.6 to 1.6 GB here with nobody online.
- iOS apps can't start other programs, so Java must run inside the app. Spigot's BuildTools and the Forge installers
  start their own programs and would need another approach.
