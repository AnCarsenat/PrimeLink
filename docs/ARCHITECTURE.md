# Architecture

## Cargo workspace

```
PrimeLink/
├── Cargo.toml                 # [workspace]
├── crates/
│   ├── primelink-core/        # library: USB transport + protocol + file formats
│   ├── primelink-fs/          # library: FUSE filesystem on top of core
│   ├── primelink-pr1sme/      # library: Pr1sme G2 first test (checks, step machine), see PR1SME.md
│   ├── primelink-cli/         # binary `primelink`
│   └── primelink-gui/         # binary `primelink-gui`
├── captures/                  # USB dumps used for reverse engineering + tests
├── packaging/
│   ├── 70-hp-prime.rules      # udev rule
│   └── primelink.desktop
└── docs/
```

### primelink-core

Layers, bottom to top:

1. **`transport`**: trait `Transport { fn write(&mut self, &[u8]); fn read(&mut self, timeout) -> Vec<u8>; }`
   - `HidTransport`: real device via `hidapi` crate
   - `MockTransport`: replays captures for tests
2. **`packet`**: framing. Split a message into 64-byte HID reports, reassemble replies,
   sequence numbers / checksums if the protocol uses them.
3. **`protocol`**: typed commands and replies.
   ```rust
   enum Command { Identify, Screenshot { format: ImgFormat }, ListFiles, GetFile(Name), PutFile(PrimeFile), ... }
   enum Reply   { Info(CalcInfo), Image(Vec<u8>), FileList(Vec<FileEntry>), File(PrimeFile), Ack, Error(Code) }
   ```
4. **`files`**: parse/serialize `.hpprgm`, `.hpappdir`, `.hpnote` (headers, names, encoding:
   Prime strings are probably UTF-16LE, to verify).
5. **`device`**: high-level API used by the CLI, GUI and FS:
   ```rust
   impl Calculator {
       fn find() -> Result<Vec<DeviceInfo>>;
       fn open(info: &DeviceInfo) -> Result<Self>;
       fn info(&mut self) -> Result<CalcInfo>;
       fn screenshot(&mut self) -> Result<image::RgbaImage>;
       fn list(&mut self) -> Result<Vec<FileEntry>>;
       fn pull(&mut self, name: &str) -> Result<PrimeFile>;
       fn push(&mut self, file: &PrimeFile) -> Result<()>;
   }
   ```

Errors: one `thiserror` enum (`NotFound`, `Permission` (hint: udev rule), `Timeout`,
`Protocol(String)`, `Calculator(Code)`, `Io`).

### Concurrency: one owner of the device

USB HID is one request at a time. GUI, FUSE and hot-plug watcher all need the device, so:

- A single **device worker thread** owns `Calculator`.
- Others send requests through a channel (`crossbeam-channel` or `std::sync::mpsc`)
  carrying a `oneshot` reply sender.
- Worker serializes requests, handles reconnect, and broadcasts events
  (`Connected(info)`, `Disconnected`) to subscribers.

```
 ┌──────────┐   requests   ┌───────────────┐   HID   ┌──────────┐
 │  GUI     │ ───────────▶ │ device worker │ ◀─────▶ │ HP Prime │
 │  FUSE    │ ◀─────────── │ (owns handle) │         └──────────┘
 │  CLI     │   replies    └───────┬───────┘
 └──────────┘                      │ events (connected / disconnected)
                                   ▼
                              subscribers
```

No async runtime needed. Plain threads keep `fuser` and `egui` simple. Revisit if needed.

### primelink-fs

`fuser::Filesystem` impl that talks to the device worker. Details in
[FUSE_DOLPHIN.md](FUSE_DOLPHIN.md). Runs in a background thread (`fuser::spawn_mount2`), so the
returned `BackgroundSession` unmounts on drop.

### primelink-cli

`clap` derive. Subcommands: `info`, `screenshot`, `ls`, `pull`, `push`, `rm`, `mount`, `raw`.
`--verbose` dumps packets in hex (useful while reversing).

### primelink-gui

`eframe` (egui). Single window:

```
┌───────────────────────────────────────────────┐
│ ● Connected: "MyPrime"  FW 2.1.14730  [Mount] │
├──────────────┬────────────────────────────────┤
│ Programs     │                                │
│  • Foo       │      screenshot preview        │
│  • Bar       │                                │
│ Apps         │   [Refresh]  [Save PNG]        │
│ Notes        │                                │
├──────────────┴────────────────────────────────┤
│ [Send file…] [Receive] [Open in Dolphin]      │
└───────────────────────────────────────────────┘
```

GUI never blocks on USB: it sends a request and repaints when the reply arrives
(`ctx.request_repaint()` from the worker callback).

## Main dependencies (planned)

| Crate | Use |
|---|---|
| `hidapi` (feature `linux-native` or `linux-static-hidraw`) | USB HID access |
| `fuser` | FUSE filesystem |
| `eframe` / `egui` | GUI |
| `rfd` | native file dialogs |
| `clap` | CLI |
| `image` | PNG encode/decode |
| `thiserror`, `anyhow` | errors |
| `log` + `env_logger` | logging (`RUST_LOG=primelink=trace`) |
| `crossbeam-channel` | worker channels |
| `crc` | if file/packet checksums are CRC-based |
