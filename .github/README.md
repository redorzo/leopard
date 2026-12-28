<p align="center"><img src="../docs/logo.png" width="128" alt="Leopard"></p>

# Leopard

**A better Finder for macOS, written in Rust, built to copy fast over the network, with its own secure file server that you can safely put on the Internet.**

**English** · [Français](https://github.com/redorzo/leopard/blob/main/README.md) · [Español](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.es.md) · [Deutsch](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.de.md) · [Italiano](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.it.md) · [Português](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.pt-BR.md) · [Nederlands](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.nl.md) · [Polski](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.pl.md) · [Türkçe](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.tr.md) · [Русский](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.ru.md) · [Українська](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.uk.md) · [العربية](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.ar.md) · [हिन्दी](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.hi.md) · [Bahasa Indonesia](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.id.md) · [Tiếng Việt](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.vi.md) · [简体中文](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.zh-CN.md) · [日本語](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.ja.md) · [한국어](https://github.com/redorzo/leopard/blob/main/docs/i18n/README.ko.md)

> **Name.** Leopard is the name of the project; **Ferrite** is the name of its transfer protocol. For now the app, the binaries and the Rust crates still carry the Ferrite name (`Ferrite.app`, `ferrite-server`, `ferrite`, `ferrite-*`), and the commands below use these names.

<p align="center"><img src="../docs/screenshot.png" width="900" alt="Leopard"></p>

Four pieces share the same engine:

| | What | Where |
|---|---|---|
| **Ferrite.app** | Dual-pane file manager for macOS, local and remote | `crates/ferrite-app` |
| **ferrite-server** | QUIC + TLS 1.3 file server, no passwords, a replacement for Samba | `crates/ferrite-server` |
| **ferrite** | Command-line tool: `ls`, `get`, `put`, `cp`… | `crates/ferrite-cli` |
| **Ferrite Photos** | Instagram-style iPhone and Mac app to browse your memories from the server | `apps/FerritePhotos` |

---

## Quick start

**Download:** the [latest release](https://github.com/redorzo/leopard/releases/latest) has the app for Apple Silicon Macs and the server and CLI for macOS and Linux (first launch on macOS: System Settings → Privacy & Security → Open Anyway). Or build everything yourself:

Requirements: macOS 12 or later, [Rust](https://rustup.rs) 1.85 or later (edition 2024), Xcode command-line tools (`xcode-select --install`).

```bash
scripts/bundle-macos.sh
```

This script builds in release mode (LTO) and produces:

- `dist/Ferrite.app`: the app, ad-hoc signed, to drag into `/Applications`;
- `dist/ferrite-server`: the server;
- `dist/ferrite`: the CLI.

To iterate faster during development: `PROFILE=debug scripts/bundle-macos.sh`, or `cargo run -p ferrite-app`.

### A server in 3 commands

On the machine that holds the files (Mac, Linux NAS, VPS…):

```bash
ferrite-server init --share photos=/Volumes/Data/Photos --share docs=/srv/docs
```

```bash
ferrite-server invite --user alice --share '*'
```

```bash
ferrite-server run
```

`invite` prints a `ferrite://host:7744?fp=…&invite=…` link (and a QR code for the iPhone). In Ferrite.app: **Se connecter…** (Connect) → paste the link. The link carries the server's fingerprint, which authenticates the server from the very first connection, and a single-use invitation that registers the device's key. After that there is nothing more to do: the device is recognised on every connection.

You can also open the app straight on a folder or a server, one argument per pane:

```bash
open -a Ferrite --args ~/Downloads "ferrite://nas.local/photos/2025"
```

---

## The app

Ferrite looks like the Finder: sidebar (Favourites, Locations, Ferrite servers), unified toolbar with the traffic lights, real system icons (special folders, apps, file types), localised names, Name / Date Modified / Size / Kind columns, path bar and status bar, list or icon view (⌘1 / ⌘2), light or dark theme following the system, and the macOS accent colour. The interface is currently in French. What it does on top:

- **Dual pane** (can be turned off): a copy is F5, a move is F6. Drag and drop between panes, onto the sidebar, or from the Finder.
- **Local and remote in the same interface**: a server share is browsed like a folder. Copy from the Mac to the server, from the server to the Mac, move, rename, delete, create folders.
- **Transfer queue**: live throughput, time remaining, skipped files, detailed errors, cancel. Identical files already present at the destination are recognised and skipped.
- **Instant listing**: `getattrlistbulk` (one system call for hundreds of entries), virtualised list (100,000 files don't slow the display down), natural sort ("photo 2" before "photo 10").
- **Search**: the toolbar search field filters as you type; **Return** searches all subfolders, locally and on the server. Type a path (`/…` or `~/…`) and press Return to go straight there.
- **Quick Look** (Space), opening a remote file (downloaded to the cache, then opened), Trash for local files, volumes and external drives in the sidebar.
- **Conflicts**: smart "keep both" (identical files are skipped, others are renamed "name 2"), replace, or skip. Configurable in **Settings**, together with parallelism, compression and resume.

### Shortcuts

| Key | Action |
|---|---|
| ↑ ↓, ⇞ ⇟, ↖ ↘ | Move (⇧ to extend the selection) |
| Return, ⌘↓ | Open |
| ⌘↑, ⌫ | Parent folder |
| ⌘[ ⌘] | Back / forward |
| Tab | Switch pane |
| Space | Quick Look |
| ⌘C ⌘X ⌘V, ⌥⌘V | Copy, cut, paste, move here |
| F5 / F6 | Copy / move to the other pane |
| F2 | Rename |
| ⇧⌘N | New folder |
| ⌘⌫ | Move to Trash (delete on a server, with confirmation) |
| ⌘F, ⇧⌘G | Search / go to folder |
| ⌘1 / ⌘2 | Icon view / list view |
| ⌘R | Refresh |
| ⇧⌘. | Show hidden files |
| letters | Jump to the file that starts with them |

The same actions are in the context menu (right click) and in the toolbar's "…" menu.

---

## Architecture

```
crates/
  ferrite-core    Local engine: getattrlistbulk listing, parallel copy (APFS clonefile,
                  copyfile, sparse files), atomic writes, shared progress
  ferrite-net     Protocol: QUIC (quinn) + TLS 1.3 (rustls), Ed25519 identity, invitations,
                  parallel transfers, adaptive zstd, resume, BLAKE3 verification
  ferrite-server  Server: sandboxed shares (cap-std), users and devices,
                  anti-bruteforce, audit log, photo/video index and thumbnails
  ferrite-cli     The "ferrite" binary
  ferrite-app     Ferrite.app (egui/eframe, GPU rendering with wgpu, tokio runtime)
  ferrite-ffi     C bridge for the Swift app Ferrite Photos
apps/FerritePhotos  SwiftUI app for iPhone and Mac
deploy/            launchd (macOS) and systemd (Linux) services
scripts/           Building Ferrite.app
```

The interface never blocks: everything that touches the disk or the network runs on a separate tokio runtime and comes back to the interface through a channel.

---

## Why it is faster than the Finder and SMB

**Locally**

- Copy on the same APFS volume: **cloning** (`clonefile`) instead of copying. Instant whatever the size, and not one extra byte on disk.
- Several files copied **in parallel** (8 workers by default): a huge gain on SSDs and with thousands of small files, where the Finder copies mostly one after another.
- Empty regions of disk images and virtual machines stay **holes** (sparse files) instead of being written.
- Listing with one batched system call (`getattrlistbulk`) instead of `readdir` followed by one `stat` per file.

**Over the network**

- **QUIC** (UDP): each file travels on its own stream. Dozens of files are in flight at once, which hides latency. SMB, on the other hand, chains request/response round trips: at a 30 ms ping it collapses with many small files.
- **BBR** congestion control and large windows: full throughput even on Wi-Fi, 4G or long distances, without collapsing at the first lost packet.
- Batched UDP sends on macOS (`sendmsg_x`/`recvmsg_x`) for the server and the CLI.
- **Adaptive zstd** compression: on for what compresses (text, logs, code), turned off automatically for photos, videos and archives.
- **Delta transfer**: when a version of the file already exists on the other side (virtual machine, database, photo catalogue, edited archive…), only its changed parts travel. Both sides cut the file by content (FastCDC), so an insertion at the start does not shift everything. Automatic from 4 MiB, for uploads and downloads, including when the old version is kept next to the new one.
- **RAM and SSD as buffers** on the server: up to 512 MB received ahead when the disk is busy, large replaced files published without waiting for the disk, and a cache of file cuts on an SSD (see "Putting the server on the Internet"). On a NAS with hard drives, a 4.3 GB delta download reads only the 0.4 GB that changed.
- **Resume** of interrupted transfers, and **BLAKE3** integrity check of every complete file.
- Writing into a hidden partial file, published with an atomic rename: never a half-copied file that looks like a real one.

All copies are bit-exact: no lossy mode, ever.

---

## Security: why it can go on the Internet (and Samba can't)

| | Samba / SMB | Ferrite |
|---|---|---|
| Exposure | TCP 445 (+137-139), **never** to be opened to the Internet | A single **UDP 7744** port, designed to be public |
| Encryption | Optional, depending on version and config | **Mandatory TLS 1.3**, hybrid post-quantum key exchange (X25519 + ML-KEM-768) |
| Server identity | Rarely checked | Certificate **pinned by fingerprint**, provided in the invitation link. Blocking alert if it changes |
| Authentication | Password (NTLM: offline attacks, relaying) | **No password**: one Ed25519 key per device, signature bound to the TLS channel (a man in the middle cannot replay it) |
| Adding a device | Create an account, send a password | Single-use, expiring **invitation**, stored hashed |
| Brute force | Nothing by default (add fail2ban) | Automatic ban per IP (per /64 in IPv6), connection and handshake caps per prefix, QUIC address validation against spoofing and amplification |
| Confinement | Symlinks and "wide links" depending on config | Every share is a **sandbox** (`cap-std`): `..`, absolute paths and links that leave the share are refused |
| Revocation | Change the password | **Instant**, open sessions included (`ferrite-server user revoke-key`) |
| Permissions | Per share / ACL | Per user and per share, read-only or read-write |
| Code | C, long history of critical vulnerabilities | Rust, protocol and cryptography in Rust (rustls, aws-lc-rs) |

Everything is logged: connections, refusals, bans, write operations.

If an unknown device connects without an invitation, the app shows its public key so it can be sent to the administrator, who authorises it with `ferrite-server user add`.

---

## Putting the server on the Internet

1. **Port**: forward **UDP port 7744** on your router to the server (with IPv6, just open the firewall for that port). No TCP port needs to be opened.
2. **Public name**: `ferrite-server init --public-host files.example.com`, or `public_host = "…"` in `config.toml`, so that invitation links contain the right address. A dynamic DNS name is enough.
3. **Behind CGNAT** (common on 4G and with some fibre providers): go through Tailscale/WireGuard, or a small VPS.
4. **Check the fingerprint**: `ferrite-server fingerprint` on the server must match what the client shows.

Useful settings in `~/.ferrite-server/config.toml`: `max_connections`, `max_connections_per_ip`, `max_auth_failures`, `ban_seconds`, `handshake_timeout_secs`, `require_address_validation`, `fsync`, `thumb_cache_mb`, `prepare_on_start`, `signature_cache_mb` (cache of file cuts for delta transfer, 1 GB by default, 0 to disable), `signature_precompute_mb` (size from which a received file is cut in advance, 64 MB by default), `verify_writes` (re-reads received files from disk, on by default).

**RAM and SSD as buffers.** Put the server's folder (`~/.ferrite-server`) on an SSD, even if the shares live on hard drives:

- **RAM**: a received file is written to memory at network speed while the disk catches up in parallel. On Linux, a large file that replaces another is published without waiting for the disk (ext4 would otherwise wait until everything is written: 8 s for 2 GB on a hard drive). The old version stays hidden next to it until the new one is really on disk, and a journal on the SSD records every pending publication. After a power cut, each replaced file is either the new verified version or the previous one, never a mix. With `fsync = true`, the server instead waits until each file is on disk before confirming.
- **SSD**: the cuts of large files (delta transfer) are kept there, computed right after they are received, while they are still in RAM. A new delta upload then reads nothing from the hard drive, and a delta download reads only the changed parts from it.

**Unstable machine or no ECC memory.** Ferrite is built to survive a server that crashes:

- **Automatic resume**: if the server restarts in the middle of a copy (crash, power cut, update), the client waits up to 15 minutes for it to come back, reconnects with the same fingerprint and the same key, then resumes every file where it stopped. A silent server is detected within 30 s. In the app, the next action reconnects on its own.
- **RAM errors**: every received file is checked end to end (BLAKE3). On Linux it is also re-read from disk once written (from 256 KiB, in the background at low priority): a RAM bit that flipped before the write is detected, the damaged version is set aside as `name.ferrite-corrompu` and the old version is put back when it still exists. The server log reports it as an error.
- **Memory**: buffers are sized to the RAM actually available (machine, or systemd/Docker limit), thumbnail tools have a memory cap, and background tasks pause when the machine drops below 5% free memory.
- **Watchdog**: with the provided systemd unit, a frozen server is restarted after one minute, a stopped server is always restarted, Ferrite cannot take more than half the RAM and the kernel sacrifices it last when memory runs out.

None of this replaces ECC memory on a server that holds important data.

Managing the server:

```
ferrite-server invite --user NAME --share photos:ro --ttl 7d --uses 2
ferrite-server invites | revoke-invite ID
ferrite-server user list | add | remove | revoke-key
ferrite-server share list | add | remove
ferrite-server fingerprint
```

### Starting the server at boot

- **macOS**: `deploy/install-macos.sh` installs and starts a launchd agent `fr.ferrite.server` (automatic restart, log in `~/.ferrite-server/ferrite-server.log`). `deploy/install-macos.sh --uninstall` removes it. For shares in Documents, Photos or on an external drive, allow `ferrite-server` in **System Settings → Privacy & Security → Full Disk Access**.
- **Linux**: `deploy/ferrite-server.service`, a hardened systemd unit (dedicated user, read-only system, no capabilities, system call filtering) with systematic restart, watchdog and memory cap. Instructions are at the top of the file. Remember to list the shared folders in `ReadWritePaths`.

---

## The `ferrite` CLI

```bash
ferrite connect "ferrite://nas.local:7744?fp=…&invite=…"   # first connection
ferrite ls ferrite://nas.local/photos/2025
ferrite get ferrite://nas.local/photos/2025 ~/Desktop/
ferrite put ~/Movies/holidays.mov ferrite://nas.local/photos/2025/
ferrite cp ~/big-folder /Volumes/Backup/                    # parallel local copy + APFS cloning
ferrite key                                                 # this device's public key
```

The app and the CLI share the same identity and the same known servers (`~/Library/Application Support/Ferrite`; the `FERRITE_CLIENT_DIR` variable lets you use another one).

---

## Ferrite Photos

The iPhone and Mac app to browse your holiday photos and videos from the server, Instagram-style: a feed per trip, "4 years ago today" stories, browsing by month, favourites, a map of places. Thumbnails are generated and cached by the server; the original is downloaded only for a video or a share.

Everything is explained (in French for now) in [apps/FerritePhotos/README.md](https://github.com/redorzo/leopard/blob/main/apps/FerritePhotos/README.md).

---

## Tests

```bash
cargo test -p ferrite-core -p ferrite-net -p ferrite-server -p ferrite-app
```

The end-to-end tests (`crates/ferrite-server/tests/e2e.rs`) start a real server and check, among other things: detection of a spoofed server, single-use invitations, refusal of `..` and of symlinks that leave a share, parallel transfers in both directions, resume, read-only shares, instant revocation, delta transfer in both directions, fast publication, the cut cache, and a server restarted in the middle of a copy (upload and download resume on their own, with exact progress). Unit tests replay every possible state after a power cut during a publication, and the setting aside of a file damaged on disk.

---

## Current limits and what's next

- **No mounting in the Finder**: Ferrite is not a file system. Other apps cannot open a server file directly (Ferrite downloads it to its cache first). A possible next step: a File Provider extension.
- **No live watching**: a local folder refreshes when you come back to the app, after each operation and with ⌘R (no FSEvents yet).
- **Server-to-server copy** is not supported (go through the Mac).
- **Dragging from Ferrite to the Finder** is not supported (the other way round works).
- The interface is in French only for now.
- No graphical Windows or Linux client (the CLI and the server run on Linux).
- Ad-hoc signing only: on another Mac, open the app the first time with right click → Open, or sign it with a Developer ID certificate and notarise it.

## Contributing

Issues and pull requests are welcome. Please run the tests above before sending a change, and never commit real IP addresses, paths or names: use `203.0.113.x`, `2001:db8::` and `alice` in examples and tests.

Translations of this page may lag behind the English version, which is the reference.

## Licence

[MIT](https://github.com/redorzo/leopard/blob/main/LICENSE).
