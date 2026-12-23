ZMF HOSTING ENGINE 0.1.0 - The Beginning

Runs Minecraft Java servers on this computer and lets the ZMF Server Hosting iPhone app manage them.
This computer must stay on and connected to the internet for your servers to stay online.

INSTALLED VERSION
  1. Start menu > ZMF Server Hosting > Pair a Phone.
  2. Scan the code with the app.
  The engine runs as a Windows service. Data: C:\ProgramData\ZMF Hosting Engine

PORTABLE VERSION
  1. Run "Start Engine.cmd" and keep the window open.
  2. Run "Pair a Phone.cmd" and scan the code.
  Data: the "data" folder next to the program.

COMMANDS
  zmf-engine run | setup | pair [--role owner|admin|moderator|readonly]
  zmf-engine service install | uninstall | start | stop   (administrator)

Do not forward the management port (8443) on your router. To manage servers away from
home, use a VPN such as Tailscale or WireGuard.

ZMF Server Hosting is not an official Minecraft product and is not approved by or
associated with Mojang or Microsoft.
