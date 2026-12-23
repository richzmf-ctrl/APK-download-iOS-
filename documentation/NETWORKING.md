# Letting friends join

Each server's **Connect** page shows its real addresses and can test it from the internet.

| Way | Router changes | Notes |
|---|---|---|
| Same network | none | Use the address shown under "On your network". |
| Tunnel such as Playit.gg | none | Runs a small program on the computer. One tunnel per server; check the provider's current limits for two. |
| Port forwarding | yes | Forward only the Minecraft port (25565, 25566 …). Doesn't work behind CGNAT. |
| VPN such as Tailscale | none | Most private. Every player installs the VPN. |
| Own domain | optional | A record, plus an SRV record for ports other than 25565. Never required. |

The app guides you through Playit; it doesn't install it or create the tunnel for you.

**Never forward port 8443.** That is the control connection. To manage servers while away from home, join
your network through a VPN and pair the phone with the computer's VPN address.

Port 8765 carries only the SMP application form and is off by default. It is plain HTTP, meant for your own network
or to be placed behind a tunnel or reverse proxy that adds HTTPS.

This software is not a cloud service. Your computer, its power and its internet connection do the hosting.
