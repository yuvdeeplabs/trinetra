# Privacy

Trinetra is local-first. It has no account, no telemetry, no analytics, no crash reporting and
no advertising, and it sends nothing about your traffic to the project or to anyone else.

## What Trinetra reads

- **Packet headers and handshakes** on the network adapter that carries your default route:
  addresses, ports, byte counts, and the server names visible in DNS answers and in TLS and QUIC
  handshakes. Packet payloads (page content, messages, files) are not stored or analysed, except
  in a **full packet capture** that you start yourself (with a privacy warning each time). Those
  files stay in the app's data folder until you delete them. See [CAPTURE.md](CAPTURE.md).
- **Which app owns each connection**, from your operating system's list of open connections and,
  where available, kernel events (Windows ETW as administrator; Linux eBPF).

## What Trinetra stores

- **History**: traffic totals per app, service and network over time, in a local SQLite file
  (`history.sqlite` in the app's data folder). You choose how long it's kept, you can pause it,
  and *History → Delete all history* erases it.
  - Windows: `%LOCALAPPDATA%\app.trinetra.desktop`
  - Linux: `~/.local/share/app.trinetra.desktop`
  - macOS: `~/Library/Application Support/app.trinetra.desktop`
- **Bandwidth accounting** (`accounting.sqlite`): byte totals per network interface from the
  system's counters, per 5 minutes, hour, day and month. No addresses, sites or app names.
  Recording can be switched off in *History → Bandwidth → Recording settings*.
- **Resource history** (`ai.sqlite`, v0.5 builds): processor, memory, GPU and network readings per
  minute, kept 14 days. AI activity is added only if you turn AI observability on; prompts and
  responses are not recorded.
- **Daily totals** (builds with AI observability, since v0.5.0-rc.3): bytes per app, service and network
  for each day, kept 90 days for the Usage Explorer, whatever the detail retention is. No addresses,
  connections or packets. *Delete all history* deletes them too.
- **Settings**: the retention period is kept in the history file; interface preferences in the
  app's local web storage on this computer.
- Live connection details are kept in memory only while the app runs.
- **Responsiveness log** (`diag.log`, at most about 2 MB): only anomalies such as a lock held
  for more than 250 ms, a stalled window or a pause in capture updates, with internal code
  locations and times. It contains no addresses, names or traffic, and is never sent anywhere.
  It's there so you can attach it to a bug report if Trinetra ever stops responding.

The generative views (Bindu, Living Earth, Sigils) are drawn on your computer from the traffic data
Trinetra already keeps, and send nothing. The Earth imagery and country shapes are bundled with
the app.

## What leaves your computer

Trinetra's own code sends something only when you click for it, or, for the daily update check, after you
agreed to it (first launch or *About > Updates*; off otherwise):

| Action | Sent to | What is sent |
|---|---|---|
| Atlas *Look up on RIPEstat*, routing history, neighbours | RIPE NCC (`stat.ripe.net`) | The selected address, prefix or ASN |
| Atlas *Look up RDAP* | The authoritative registry's RDAP server (found offline from IANA bootstrap data) | The selected address, prefix, ASN or domain |
| Atlas *Look up WHOIS* | `whois.iana.org`, then at most three servers it refers to (plain text, port 43) | The same |
| Atlas DNS lookups | Your system's configured DNS resolvers | The domain, or the address for a reverse lookup |
| Atlas *Traceroute* / *Measure latency and path* | The selected address and routers on the way | TCP handshakes and traceroute probes |
| Atlas *Download City Lite* | DB-IP (`download.db-ip.com`) | An ordinary file download |
| About *Check for updates* and *Download*, or the daily check if you turned it on (builds with in-app updates) | GitHub (`github.com`, which passes downloads to `githubusercontent.com`) | Ordinary file downloads, with the program name `Trinetra`; not your version or anything about this computer |

Private, loopback, link-local and other special addresses are never sent to these services.

Trinetra does not resolve host names over the network; it only reads DNS answers your computer
already received. IP-to-ASN and country information comes from the bundled offline DB-IP Lite
database.

### Microsoft WebView2 (Windows)

The table covers Trinetra's own code. On Windows the interface is drawn by Microsoft's WebView2
runtime, a Windows component that makes connections of its own, so Trinetra **as a whole is not
connection-free**. Checked on December 15, 2026 with runtime 159.0.4402.55 and v0.5.0-rc.2:

**Observed**
- About 3 seconds after a window opens, the runtime's browser process opens two HTTPS connections to
  `substrate.office.com` (Microsoft 365), and keeps them while the window is open. One session of
  under a minute sent about 9 KB and received about 17 KB.
- rc.1 made the same two connections. With every window closed, the runtime exits and no connection is left.
- Trinetra's pages loaded only from the app itself (`tauri.localhost`). The Microsoft connections don't
  appear in the runtime's own network log, so they aren't requests from Trinetra's pages.
- The runtime also looks up the name `wpad`, the automatic proxy discovery of Windows.

**Not known:** what the connections carry (they are encrypted and Trinetra doesn't intercept them) and
why they are made. Others report the same from apps that show only local content, with no answer from Microsoft so far
([WebView2Feedback#5760](https://github.com/MicrosoftEdge/WebView2Feedback/issues/5760)).

**What Microsoft documents** ([data and privacy in WebView2](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/data-privacy),
[WebView2 policies](https://learn.microsoft.com/en-us/deployedge/microsoft-edge-webview-policies)):

| Control | Who sets it | What it covers |
|---|---|---|
| Windows *Settings > Privacy & security > Diagnostics & feedback* | You | Optional WebView2 diagnostic data. Required data is collected either way. |
| SmartScreen | The app | Trinetra's windows load only its own pages, and it starts WebView2 with SmartScreen off (the default of Tauri, the app framework), as in every version so far. Windows' own SmartScreen is not affected. |
| Crash reports | The app | WebView2 sends its own crash dumps to Microsoft by default. Trinetra doesn't change that. |
| `ExperimentationAndConfigurationServiceControl` | An administrator | Contact with Microsoft's configuration service, which was not seen here. Microsoft advises against turning it off. |

We found no documented setting that turns off all of the runtime's connections, or these two in particular.
Trinetra already passes switches that reduce background traffic (`--disable-background-networking`,
`--disable-component-update`, `--disable-sync` and others); they don't stop these. Undocumented
switches reported elsewhere are not used. Trinetra shows this traffic like any other, marked as its own.

## Privileges

The app itself never runs as root or administrator. Capture runs through Npcap (Windows), two
small group-restricted helpers (Linux) or the `access_bpf` group (macOS). See
[Privacy and privileges](../README.md#privacy-and-privileges) and [ARCHITECTURE.md](ARCHITECTURE.md).

## Sharing screenshots and reports

Trinetra's pages show your addresses, the sites and services you use and your provider. Remove
them before sharing a screenshot or bug report.
