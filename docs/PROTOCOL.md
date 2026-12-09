# USB protocol notes

HP has never published the Prime's protocol. This file tracks what is **known**, what is
**assumed**, and what is **unknown**. Implementation: `crates/primelink-core/src/{packet,protocol}.rs`.

Legend: ✅ confirmed on a real Prime (USB id `03f0:1541`, product string "Prime Graphing Calculator", 2015 hardware, current firmware) · 🟡 from libhpcalcs (2013-2014), not verified · ❌ tried, does not work as libhpcalcs described · ❓ unknown

## Device

| Item | Value | Status |
|---|---|---|
| USB class | HID, unnumbered reports | ✅ |
| Vendor ID | `0x03F0` (Hewlett-Packard) | ✅ |
| Product ID (normal mode) | `0x1541` ✅ original Prime, current firmware; `0x0441` 🟡 older firmware; `0x2441` ✅ Prime G2 | ✅ |
| Product ID (recovery mode) | different, value unknown | ❓ |
| Report size | 64 bytes on the original Prime, 1024 on the G2 (host writes `0x00` report ID + one report) | ✅ |

## Prime G2

Tested on a Prime G2 (USB `03f0:2441`, product string "Prime G2", firmware `V2.060.650`). ✅

- High-speed USB, **1024-byte** HID reports (report descriptor: 8 bits × 1024, in and out, no
  report ID). Same framing, `[seq][1023 payload bytes]`. PrimeLink reads the size from the
  descriptor.
- Same commands and info layout as the original Prime (info, screenshots, backup, file send).
- **Text objects must end with a UTF-16 NUL.** Without it the G2 stores 12 extra bytes of
  leftover memory after the source, different on every read (the original Prime appended the
  NUL itself). PrimeLink always terminates programs and notes it sends.
- Its device node gets no automatic user access on Linux: install the udev rule.
- **App objects** (type `02`) are sections, each `u32 BE length` + bytes: the app (same as a
  Connectivity Kit `.hpapp` file, starting `7c 61 8a b2`), its note (UTF-16, NUL-terminated),
  its program (UTF-16 source, NUL-terminated). The calculator rewrites the app's state and
  compiles the program itself; a compiled program section is discarded (stored as an empty
  10-byte header). Separate app-note (`07`) / app-program (`08`) objects are ignored.
- How app files (Python `main.py`, icons) are sent is unknown: capture from the kit needed.

## Connectivity Kit exports

`.hpprgm` / `.hpappprgm` start with `7c 61 8a b2`, then compiled data. When the program has
PPL source, it is stored inside as `u32 LE byte length`, a 4-byte tag, UTF-16LE text, NUL,
padding: identical to the author's source with LF line endings (checked against an archive
shipping both). PrimeLink sends that source; the calculator compiles it (confirmed on a G2).

## Framing

Each report: `[seq][63 payload bytes]`.

- `seq` restarts at `0x00` for every message, increments per report, goes `0xFE → 0x00`
  (`0xFF` is never used as a sequence number). ✅ (wrap not yet observed)
- Reports from the calculator whose first byte is `0xFF` are out-of-band (status / ready
  signal) and are not part of the message. 🟡 Meaning of their second byte ❓
- Most messages start with a 6-byte header: `cmd, 0x01, size (u32 big-endian)`, where
  `size` counts the bytes after the header. ✅
- A reply ends when `size + 6` bytes have arrived, or on a report shorter than 64 bytes. 🟡
- No per-report ack from host. 🟡

## Checksum

CRC-16/XMODEM (poly `0x1021`, init `0`, no reflection). ✅ (file and screenshot layouts below both match real replies)

- **File messages**: CRC field at offsets 8-9, **little-endian**, computed with the field
  zeroed over the first `size` bytes of the message (the *last* 6 bytes are excluded; odd but
  that's what the calc does).
- **Screenshots**: CRC at offsets 6-7, **big-endian**, computed over bytes `6..end` with the
  field zeroed.

## Commands

| ID | Name | Request | Reply | Status |
|---|---|---|---|---|
| `FF` | Check ready | `FF` | 1 byte | 🟡 |
| `FA` | Get info | `FA` | header + 108 bytes, see below | ✅ |
| `FC` | Screenshot | `FC fmt` | `FC 01 size crc(BE) fmt FF FF FF FF <PNG>` | ✅ all 4 formats |
| `F9` | Backup (all objects) | `F9` | series of `F7` file messages, ends with `F9 01 00 00 00 00` | ✅ (45 objects in < 1 s) |
| `F8` | Request one file | file message, no data | — | ❌ no reply on current firmware; PrimeLink reads everything instead |
| `F7` | File | file message | none | ✅ object is stored, but **no status reply** (libhpcalcs expected one). Text gets a trailing UTF-16 NUL appended. |
| `F2` | Chat text | header + UTF-16LE | — | ❌ accepted, but nothing visible on screen (probably a classroom/wireless feature) |
| `EC` | Key press | header + key code(s) | — | 🟡 key code table ❓ |
| `E7` | Set date/time | header + `00 00 54 1E yy mm dd hh mi ss` | — | 🟡 first 4 bytes ❓ |
| ? | List directory | — | — | ❓ (backup is used instead) |
| ? | Delete object | — | — | ❓ capture from the official kit |
| ? | Rename object | — | — | ❓ |
| ? | Exam mode activate/configure | — | — | ❓ (configs are type `0B` objects, e.g. `Custom Mode`) |
| ? | Firmware update | — | — | ❓ see [FIRMWARE.md](FIRMWARE.md) |

### Info reply (`FA`)

Body after the 6-byte header (108 bytes on the test calculator): ✅

```
off  size  field
0    64    calculator name, UTF-16LE, NUL padded (empty if none set)
64   12    unknown: 00 10 00 00 18 20 06 37 29 36 00 00
76   16    version string, ASCII, NUL padded ("V0.050.640"; which component is unknown)
92   16    serial number, ASCII, NUL padded
```

### Screenshot formats (`fmt`)

`08` 320×240 16-bit · `09` 320×240 4-bit · `0A` 160×120 16-bit · `0B` 160×120 4-bit. ✅

Quirks (handled by `protocol::fix_screenshot_png`): ✅
- 16-bit formats are PNGs labelled **16-bit grayscale**, but each sample is a **little-endian RGB555** pixel.
- 4-bit formats are paletted PNGs with **red and blue swapped** in the palette.

### File message

```
off  size  field
0    1     cmd (F7 / F8)
1    1     0x01
2    4     size, big-endian (bytes after offset 6)
6    1     object type
7    1     name length in bytes
8    2     CRC16, little-endian
10   n     name, UTF-16LE, no terminator
10+n ...   data
```

### Object types

| Byte | Type | Extension |
|---|---|---|
| 00 | Settings | in name: `calc.hpsettings`, `cas.hpsettings`, `calc.hpvars`, `settings` ✅ (older firmware: `calc.settings`, `cas.settings`) |
| 02 | App | `.hpapp`; built-in apps are named with a leading `&`, e.g. `&Function` ✅ |
| 03 | List (L0-L9) | `.hplist` |
| 04 | Matrix (M0-M9) | `.hpmatrix` |
| 05 | Note | `.hpnote` |
| 06 | Program | `.hpprgm` |
| 07 | App note (tentative) | `.hpappnote` |
| 08 | App program (tentative) | `.hpappprgm` |
| 09 | Complex (Z0-Z9) | `.hpcomplex` |
| 0A | Real (A-Z, θ) | `.hpreal` |
| 0B | Exam mode config | named by the user, e.g. `Custom Mode` ✅ (PrimeLink: `NAME.hpexam`) |

Programs and notes are UTF-16LE text. A leading BOM must be stripped (old firmware rejects it).

## Open questions

- `.hpprgm` files **exported by the official kit** carry a metadata header before the
  source. libhpcalcs required stripping it by hand. Decode it from a kit export. ❓
- ~~Does current firmware still speak this protocol?~~ Yes, see ✅ marks.
- `F7` push sends no status on current firmware: how does the official kit detect "calculator full" or a rejected file? ❓

## How to reverse a feature

1. In the Windows VM, open the Connectivity Kit, connect calculator.
2. On the Linux host: `sudo modprobe usbmon`, start Wireshark on `usbmonN`
   (N = bus number from `lsusb`). Filter: `usb.device_address == <addr>`.
3. Start capture, do **one** action in the kit (for example one screenshot), stop.
4. Save as `captures/<feature>-<fw>-<n>.pcapng` + a `.md` note: what was done, file names,
   expected content.
5. Repeat with variations (different file, different size) and diff the payloads.
6. Write the decoder, add a replay test in `primelink-core` using the capture.
7. `primelink -v raw "<hex>"` sends one message and dumps every report, for poking at
   the device once a command is understood.

## Safety rules

- Never send a command ID we haven't seen the official kit send.
- Back up the calculator before testing write commands.
- Never touch recovery / bootloader mode until [FIRMWARE.md](FIRMWARE.md) steps are done.

## References

- libhpcalcs / hplp: <https://github.com/debrouxl/hplp>
- libhpcalcs announcement: <https://www.hpmuseum.org/forum/post-383.html>
- Linux and HP Prime thread: <https://www.hpmuseum.org/forum/post-114135.html>
