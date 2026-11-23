# USB protocol notes

HP has never published the Prime's protocol. This file tracks what is **known**, what is
**assumed**, and what is **unknown**. Implementation: `crates/primelink-core/src/{packet,protocol}.rs`.

Legend: ✅ confirmed on our G2 · 🟡 from libhpcalcs (2013-2014, G1 era), implemented, not yet verified · ❓ unknown

## Device

| Item | Value | Status |
|---|---|---|
| USB class | HID, unnumbered reports | 🟡 |
| Vendor ID | `0x03F0` (Hewlett-Packard) | 🟡 |
| Product ID (normal mode) | `0x0441` (older firmware), `0x1541` (newer) | 🟡 |
| Product ID (recovery mode) | different, value unknown | ❓ |
| Report size | 64 bytes (host writes `0x00` report ID + 64 bytes) | 🟡 |

## Framing

Each report: `[seq][63 payload bytes]`.

- `seq` restarts at `0x00` for every message, increments per report, goes `0xFE → 0x00`
  (`0xFF` is never used as a sequence number). 🟡
- Reports from the calculator whose first byte is `0xFF` are out-of-band (status / ready
  signal) and are not part of the message. 🟡 Meaning of their second byte ❓
- Most messages start with a 6-byte header: `cmd, 0x01, size (u32 big-endian)`, where
  `size` counts the bytes after the header. 🟡
- A reply ends when `size + 6` bytes have arrived, or on a report shorter than 64 bytes. 🟡
- No per-report ack from host. 🟡

## Checksum

CRC-16/XMODEM (poly `0x1021`, init `0`, no reflection). 🟡

- **File messages**: CRC field at offsets 8-9, **little-endian**, computed with the field
  zeroed over the first `size` bytes of the message (the *last* 6 bytes are excluded; odd but
  that's what the calc does).
- **Screenshots**: CRC at offsets 6-7, **big-endian**, computed over bytes `6..end` with the
  field zeroed.

## Commands

| ID | Name | Request | Reply | Status |
|---|---|---|---|---|
| `FF` | Check ready | `FF` | 1 byte | 🟡 |
| `FA` | Get info | `FA` | header + undocumented blob containing UTF-16LE strings (name, firmware...) | 🟡 layout ❓ |
| `FC` | Screenshot | `FC fmt` | `FC 01 size crc(BE) fmt FF FF FF FF <PNG>` | 🟡 |
| `F9` | Backup (all objects) | `F9` | series of `F7` file messages, ends with short `F9` | 🟡 |
| `F8` | Request one file | file message, no data | one `F7` file message | 🟡 |
| `F7` | File | file message | short status | 🟡 |
| `F2` | Chat text | header + UTF-16LE | — | 🟡 |
| `EC` | Key press | header + key code(s) | — | 🟡 |
| `E7` | Set date/time | header + `00 00 54 1E yy mm dd hh mi ss` | — | 🟡 first 4 bytes ❓ |
| ? | List directory | — | — | ❓ (backup is used instead) |
| ? | Delete object | — | — | ❓ |
| ? | Firmware update | — | — | ❓ see [FIRMWARE.md](FIRMWARE.md) |

### Screenshot formats (`fmt`)

`08` 320×240 16-bit PNG · `09` 320×240 4-bit · `0A` 160×120 16-bit · `0B` 160×120 4-bit. 🟡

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
| 00 | Settings | (in name: `calc.settings`, `cas.settings`) |
| 02 | App | `.hpapp` |
| 03 | List (L0-L9) | `.hplist` |
| 04 | Matrix (M0-M9) | `.hpmatrix` |
| 05 | Note | `.hpnote` |
| 06 | Program | `.hpprgm` |
| 07 | App note (tentative) | `.hpappnote` |
| 08 | App program (tentative) | `.hpappprgm` |
| 09 | Complex (Z0-Z9) | `.hpcomplex` |
| 0A | Real (A-Z, θ) | `.hpreal` |
| 0B | Exam mode config | `testmodes.hptestmodes` |

Programs and notes are UTF-16LE text. A leading BOM must be stripped (old firmware rejects it).

## Open questions

- `.hpprgm` files **exported by the official kit** carry a metadata header before the
  source. libhpcalcs required stripping it by hand. Decode it from a kit export. ❓
- Does the current G2 firmware still speak this protocol? First live test will tell.
- What does the `F7` push status byte mean (success / out of memory / name collision)? ❓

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
