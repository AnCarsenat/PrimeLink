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
| Chat, key press, raw command | CLI and GUI (Tools). Chat has no visible effect on current firmware; key codes not decoded |
| Delete object | protocol unknown |
| Firmware update | research phase, see [docs/FIRMWARE.md](docs/FIRMWARE.md) |
| Calculator as a folder (FUSE mount) | implemented on Linux: programs as `.ppl`, notes as `.txt`, compiled programs without extension; edit in place with any editor. Delete refused (protocol unknown) |
| Simulated calculator for testing (`--fake`, `PRIMELINK_FAKE=1`) | implemented |
| Community programs: browse/download hpcalc.org and GitHub (`hp-prime` topic), share your own ([docs/COMMUNITY.md](docs/COMMUNITY.md)) | implemented |
| HP Prime G2 (USB `2441`, 1024-byte reports) | supported in code, not yet tested on hardware |
| [Pr1sme](https://github.com/AnCarsenat/prisme) on a G2: host checks and guided first test (RAM boot, nothing written), CLI and GUI ([docs/PR1SME.md](docs/PR1SME.md)) | implemented, untested on hardware; Linux |

> **Tested on one real calculator** (USB id `03f0:1541`, current firmware): info, screenshots,
> full read, sending files with read-back check, folder mount and GUI all work. See
> [docs/PROTOCOL.md](docs/PROTOCOL.md) for what is confirmed. Delete, rename, exam mode setup
> and firmware update are not available yet: their protocol still has to be captured from the
> official Connectivity Kit. Back up your calculator before sending files.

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

### Linux AppImage

```bash
packaging/build-appimage.sh            # -> dist/PrimeLink-<version>-x86_64.AppImage
```

The script downloads pinned, checksum-verified `appimagetool` and AppImage runtime releases into
`.appimage-tools/` (nothing is installed system-wide). Tagged releases also attach the AppImage.

```bash
mkdir -p ~/.local/opt/primelink && cp dist/PrimeLink-*-x86_64.AppImage ~/.local/opt/primelink/
~/.local/opt/primelink/PrimeLink-*-x86_64.AppImage --integrate   # menu entry + icon + ~/.local/bin/primelink
primelink --help                                          # the CLI, through that symlink
~/.local/opt/primelink/PrimeLink-*-x86_64.AppImage --cli info     # or directly
~/.local/opt/primelink/PrimeLink-*-x86_64.AppImage --uninstall-integration
```

Starting the GUI from the AppImage also adds (or, after moving the file, updates) the menu entry
in `~/.local/share/applications/primelink.desktop`; set `PRIMELINK_NO_INTEGRATION=1` to skip
that. The udev rule above is still needed for USB access without root (it is also inside the
image under `usr/share/doc/primelink/`).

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
primelink community list 2048          # programs shared on hpcalc.org and GitHub
primelink share MyGame.ppl             # publish your program (GitHub repo tagged hp-prime)
primelink pr1sme check                 # Pr1sme on a G2: read-only checks of this computer
primelink pr1sme ramboot --dry-run     # the guided first test, with a simulated calculator
primelink --fake ls                    # any command against a simulated calculator
primelink -v raw "fa"                  # debug: send hex, dump every USB report
```

## Layout

```
crates/primelink-core   USB transport (hidapi), framing, CRC, commands, file types
crates/primelink-cli    `primelink` binary
crates/primelink-gui    `primelink-gui` binary (egui); PRIMELINK_FAKE=1 for a simulated calculator
crates/primelink-fs     FUSE filesystem (Linux)
crates/primelink-community  hpcalc.org / GitHub browsing, downloads, sharing
crates/primelink-pr1sme     Pr1sme G2 first test: checks, step machine, report (CLI and GUI)
docs/                   protocol notes, firmware research, plans
packaging/              udev rules, AppImage build (build-appimage.sh, appimage/)
```

## Documentation

| File | Content |
|---|---|
| [docs/PROTOCOL.md](docs/PROTOCOL.md) | USB protocol: framing, CRC, commands, file layout |
| [docs/COMMUNITY.md](docs/COMMUNITY.md) | Browsing and sharing programs |
| [docs/PR1SME.md](docs/PR1SME.md) | Pr1sme on a G2: checks and the guided RAM boot |
| [docs/CK_PARITY.md](docs/CK_PARITY.md) | Connectivity Kit feature checklist |
| [docs/FIRMWARE.md](docs/FIRMWARE.md) | Firmware update research plan and safety rules |
| [docs/PLAN.md](docs/PLAN.md) | Roadmap |
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | Crate layout, threading |
| [docs/FUSE_DOLPHIN.md](docs/FUSE_DOLPHIN.md) | Virtual filesystem design |
| [docs/SETUP.md](docs/SETUP.md) | Dev environment, capture setup |

## On-calculator editor

[PLEDIT](https://github.com/AnCarsenat/PLEDIT) is a PPL code editor that runs on the calculator
(syntax highlighting, completion, instruction Toolbox, touch scrolling). Get it from PrimeLink's
community browser (search "pledit").

## Credits / prior art

- [libhpcalcs / hplp](https://github.com/debrouxl/hplp) by Lionel Debroux: C library that
  partially decoded the Prime's USB protocol (2013-2014). Main reference for this project.
- HP Museum forum threads on Prime connectivity.

## Support

PrimeLink is free and open source, made in free time. If it saves you time, you can support the
work on Ko-fi: <https://ko-fi.com/ancar>. Sponsoring helps keep it maintained across Linux,
Windows and macOS and pays for test hardware.

## License

GPL-3.0-or-later. Protocol knowledge comes from libhpcalcs (GPL-2.0-or-later); code is a fresh Rust implementation.
