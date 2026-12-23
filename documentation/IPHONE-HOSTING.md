# Mode C: hosting on the iPhone itself

**Result: not included in V0.1.0.** This is an assessment from Apple's published platform rules. No prototype was built.

1. **No Java process.** iOS apps can't start other programs, and there is no supported Java runtime for iOS. A server
   would need a Java VM embedded in the app.
2. **No JIT.** Java is fast because it generates machine code at run time. iOS only allows that with a debugger-style
   entitlement that sideloaded apps can't hold permanently. Without it, Java runs interpreted, many times slower.
3. **Suspension.** iOS suspends an app soon after it leaves the screen. Background tasks are short and scheduled by
   the system. The background modes that last longer are for audio, navigation and VPN apps; using them to keep a
   server alive would be misuse, so this project doesn't.
4. **Memory.** The system ends apps that use too much. A modern server with a world wants most of what an app may use.

It could therefore only run a small, slow server while the app stays open. The app says nothing about hosting on
the phone, rather than offering a mode that wouldn't hold up.
