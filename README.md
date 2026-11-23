# PrimeLink

Open-source, cross-platform (Linux, Windows, macOS) connectivity tool for the **HP Prime**
graphing calculator, written in Rust. Replacement for HP's Connectivity Kit, which only runs
on Windows and macOS.

| Feature | Status |
|---|---|
| Detect calculator, hot-plug | implemented |
| Calculator info | implemented (reply only partly decoded) |
| Screenshot to PNG | implemented |
| Browse contents (programs, apps, notes, variables) with text preview | implemented (via backup command) |
| Send files (`.ppl` programs, `.txt` notes, no extension = compiled, old `.hpprgm` still accepted), drag & drop in GUI | implemented |
| Receive one file / full backup (folders `Programs/` `Notes/` …, same naming as the mount) | implemented |
| GUI: browse, filter, edit programs and notes and send them back, live screen, light/dark/system theme | implemented |
| Set clock | implemented (CLI + GUI) |
| Chat, key press | implemented (CLI) |
| Delete object | protocol unknown |
| Firmware update | research phase, see [docs/FIRMWARE.md](docs/FIRMWARE.md) |
| Calculator as a folder (FUSE mount) | implemented on Linux: programs as `.ppl`, notes as `.txt`, compiled programs without extension; edit in place with any editor. Delete refused (protocol unknown) |
| Simulated calculator for testing (`--fake`, `PRIMELINK_FAKE=1`) | implemented |

> **Not yet tested on hardware.** Protocol comes from libhpcalcs (2013-2014). Unit tests cover
> framing, CRC and encoding; first live test on a G2 still to do. Back up your calculator
> with the official kit before sending files.

## Build

```bash
cargo build --release
# binaries: target/release/primelink (CLI), target/release/primelink-gui
```

Linux: install the udev rule so you don't need root:

```bash
sudo cp packaging/70-hp-prime.rules /etc/udev/rules.d/
sudo udevadm control --reload && sudo udevadm trigger   # then replug
```

Windows / macOS: no driver needed (HID).

## CLI

```bash
primelink devices                      # list connected calculators
primelink info                         # name, firmware, ...
primelink screenshot -o screen.png
primelink ls                           # list everything on the calculator
primelink pull MyProg -t prgm -o .     # receive one program -> MyProg.ppl
primelink pull MyProg --print          # print program source
primelink push ./MyProg.ppl ./Todo.txt ./ROCKET   # .ppl program, .txt note, no extension = compiled
primelink backup -o prime-backup/
primelink set-time
primelink mount ~/HPPrime              # calculator as a folder until Ctrl-C (Linux)
primelink --fake ls                    # any command against a simulated calculator
primelink -v raw "fa"                  # debug: send hex, dump every USB report
```

## Layout

```
crates/primelink-core   USB transport (hidapi), framing, CRC, commands, file types
crates/primelink-cli    `primelink` binary
crates/primelink-gui    `primelink-gui` binary (egui); PRIMELINK_FAKE=1 for a simulated calculator
crates/primelink-fs     FUSE filesystem (Linux)
docs/                   protocol notes, firmware research, plans
packaging/              udev rule
```

## Documentation

| File | Content |
|---|---|
| [docs/PROTOCOL.md](docs/PROTOCOL.md) | USB protocol: framing, CRC, commands, file layout |
| [docs/FIRMWARE.md](docs/FIRMWARE.md) | Firmware update research plan and safety rules |
| [docs/PLAN.md](docs/PLAN.md) | Roadmap |
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | Crate layout, threading |
| [docs/FUSE_DOLPHIN.md](docs/FUSE_DOLPHIN.md) | Virtual filesystem design |
| [docs/SETUP.md](docs/SETUP.md) | Dev environment, capture setup |

## Credits / prior art

- [libhpcalcs / hplp](https://github.com/debrouxl/hplp) by Lionel Debroux: C library that
  partially decoded the Prime's USB protocol (2013-2014). Main reference for this project.
- HP Museum forum threads on Prime connectivity.

## License

GPL-3.0-or-later. Protocol knowledge comes from libhpcalcs (GPL-2.0-or-later); code is a fresh Rust implementation.
