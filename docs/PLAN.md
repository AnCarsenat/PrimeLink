# Project plan

## Goals

1. Reliable detection of an HP Prime (G1/G2) over USB on Linux, Windows and macOS.
2. Read calculator info.
3. Screenshot to PNG.
4. Transfer programs, apps and notes in both directions.
5. While running, expose the calculator as a filesystem visible in Dolphin (Linux/macOS only).
6. Simple GUI (plus a CLI for scripting and debugging).

Non-goals for now: exam mode. Firmware update moved to research phase (docs/FIRMWARE.md).
Target platforms: Linux, Windows, macOS (hidapi + egui).

## Milestones

### M0: Research and setup (≈ 1 week)
- [ ] `lsusb` the G2, write down VID/PID in normal mode (and recovery mode, for reference only)
- [ ] Install udev rule (see [SETUP.md](SETUP.md))
- [ ] Read libhpcalcs source: packet framing, command IDs, file types
- [ ] Set up Windows VM + official Connectivity Kit + `usbmon` / Wireshark capture
- [ ] Capture reference dumps for: connect, info, screenshot, list, send file, receive file
- [ ] Store dumps in `captures/` with notes (what was clicked, firmware version)

### M1: Core transport (≈ 1 week)
- [ ] `primelink-core`: open device with `hidapi`, send/receive raw 64-byte reports
- [ ] Packet framing layer (split/reassemble multi-report messages)
- [ ] Hot-plug detection (poll `hidapi` enumerate, later udev monitor)
- [ ] `primelink raw` CLI subcommand to send hex and dump replies (debug tool)
- [ ] Unit tests with recorded captures replayed through a mock transport

### M2: Info + screenshot (≈ 1 week)
- [ ] `info` command: name, firmware, serial, free memory (whatever the protocol exposes)
- [ ] `screenshot` command: request, decode image format, save PNG (`image` crate)
- [ ] CLI: `primelink info`, `primelink screenshot`

### M3: File listing and transfer (≈ 2-3 weeks)
- [ ] Decode the file list / variable list reply
- [ ] Receive a program (`.hpprgm`), app (`.hpappdir`), note (`.hpnote`)
- [ ] Send the same three types
- [ ] Understand file headers / checksums (CRC?) so sent files are accepted
- [ ] Handle errors: name collision, out of memory, calculator busy, cable pulled
- [ ] CLI: `ls`, `pull`, `push`, `rm` (if protocol supports delete)

### M4: FUSE mount (≈ 1-2 weeks)
- [ ] `primelink-fs` using the `fuser` crate (see [FUSE_DOLPHIN.md](FUSE_DOLPHIN.md))
- [ ] Read-only first: directory listing + read file
- [ ] Write support: create/overwrite file pushes to calculator on `release`/`flush`
- [ ] Cache directory listing, invalidate on change
- [ ] Add/remove Dolphin "Places" entry on mount/unmount
- [ ] Clean unmount on app exit, on calculator unplug, and on crash (`fusermount3 -u`)

### M5: GUI (≈ 2 weeks)
- [ ] `primelink-gui` with `eframe`/`egui`
- [ ] Status bar: connected / disconnected, calculator name, firmware
- [ ] Screenshot panel (live refresh button, save as)
- [ ] File browser: list by type, drag & drop in to send, button to receive
- [ ] "Open in Dolphin" button (mounts if needed, runs `xdg-open <mountpoint>`)
- [ ] Settings: mountpoint path, auto-mount on connect

### M6: Polish and release
- [ ] Packaging: `cargo install`, AUR `PKGBUILD`, ship udev rule + `.desktop` file
- [ ] Docs: user guide, protocol doc filled in
- [ ] Test on several firmware versions if possible

## Risks

| Risk | Impact | Mitigation |
|---|---|---|
| G2 protocol differs from what libhpcalcs decoded (original Prime, 2014) | Delays M1-M3 | Rely on fresh captures from current Connectivity Kit |
| File format has checksum / signing | Can't send files | Decode from captures; compare Connectivity Kit output byte by byte |
| Corrupting calculator memory with bad packets | Data loss | Back up with official kit first; never send unknown command IDs blindly |
| FUSE + slow USB = Dolphin freezes (thumbnails, previews) | Bad UX | Aggressive caching, disable previews for mount (see FUSE doc) |
| Firmware update changes protocol | Breakage | Log firmware version in captures; version-gate code paths |

## Ideas for later
- Full backup / restore
- Program editor with syntax highlighting for HP PPL, push on save
- Live screen mirroring (screenshot loop)
- KIO worker (`hpprime:/`) as a native Dolphin alternative to FUSE
