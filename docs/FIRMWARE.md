# Firmware update: research plan

Status: **not implemented**. Rule: no flashing code ships until an official update has been
captured and our implementation reproduces it **byte for byte** in a replay test.

## Why so strict

A wrong packet during an update can leave the calculator unbootable. A G2 in that state can
only be recovered through the i.MX Serial Download Protocol, which needs the case opened and
resistors changed on test points (see Zephray's notes below). No software fix exists.

## What is known

| Item | Info | Source |
|---|---|---|
| G2 SoC | NXP i.MX6ULL | Zephray reverse engineering |
| Recovery mode | Hold `Symb` + press `On` (reset): screen shows "recovery mode" | HP forums |
| PID in recovery mode | Differs from normal mode, value unknown | Cemetech post |
| Update transport | Official kit sends firmware over USB while calc is in recovery mode | HP forums |
| Hardware boot mode | i.MX SDP (not DFU), needs board modification | Zephray |
| G1 signing | Two-stage RSA-2048 checks in the boot chain | HP Museum forum |
| G2 signing | Unconfirmed. U-Boot and Linux have been booted from RAM on G2 via SDP | HP Museum forum |
| Known failure | USB 3 ports often fail mid-update, use USB 2 | HP forums |

## What we need to find out

1. Recovery-mode VID/PID and HID report descriptor (`lsusb -v` while in recovery).
2. Where the firmware image lives inside the Connectivity Kit install folder, and its format
   (header, version, size, checksum, signature block).
3. The update conversation: handshake, block size, per-block ack, CRC/checksum, final
   verify/reboot command, error replies.
4. Whether the kit refuses a downgrade or a mismatched model (G1 image on G2).

## Steps

1. **Static**: install the official kit in a Windows VM (or extract the installer with `7z`),
   locate the firmware file(s), note size/hash. Run `strings`/`r2` on the kit binary for
   command names and log messages around "update", "firmware", "recovery".
2. **Capture**: with `usbmon` + Wireshark on the Linux host (VM USB passthrough), record one
   full official update on a calculator that is already backed up. Record the reinstall of the
   *same* firmware version, so nothing changes on the device.
3. **Document** the conversation in `docs/PROTOCOL.md`, store the capture in `captures/`.
4. **Replay test**: implement `primelink-core::firmware` against `MockTransport`; the test feeds
   the captured calc replies and asserts our writes equal the captured host writes exactly.
5. **Dry-run mode**: CLI prints every report it would send, sends nothing.
6. Only then enable real flashing, behind a confirmation prompt, and first try it by
   re-flashing the version already installed.

## References

- Zephray, *HP Prime G2 Reverse Engineering*: <https://www.zephray.me/post/hp_prime_g2_reverse_engineering/>
- U-Boot for HP Prime G2: <https://github.com/imbushuo/uboot>
- HP Museum, *Linux already on HP Prime G2!*: <https://www.hpmuseum.org/forum/thread-13288.html>
- NXP i.MX SDP loader (reference for recovery mode): <https://github.com/reMarkable/imx_usb_loader>
