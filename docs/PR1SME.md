# Pr1sme on an HP Prime G2: the guided first test

[Pr1sme](https://github.com/AnCarsenat/prisme) is an alternative system for the HP Prime G2.
Its first test on a real calculator is a **RAM boot over USB**: the chip's boot ROM receives
U-Boot, Linux and Pr1sme into RAM and starts them. **Nothing is written to the calculator**
(NAND, fuses, power chip): switch it off or press RESET and it is a stock HP Prime again.

> **Untested on hardware.** Nobody has run this on a G2 yet. It needs opening the case (voids
> the warranty) and shorting a pad. Read Pr1sme's
> [guide](https://github.com/AnCarsenat/prisme/blob/main/docs/GUIDE.md#first-test-on-a-g2-ram-boot-nothing-written)
> first. Linux only.

PrimeLink guides the human part step by step and checks this computer. The USB part is Pr1sme's
own `tools/g2/ramboot/ramboot.sh`: PrimeLink never speaks the ROM's protocol itself and never
runs uuu.

## Commands

```bash
primelink pr1sme check                 # read-only checks of this computer, each with a fix
primelink pr1sme check --prisme ~/src/prisme   # also runs Pr1sme's tools/g2/check.sh on the kit
primelink pr1sme ramboot --dry-run     # walk every step with a simulated calculator
primelink pr1sme ramboot --prisme ~/src/prisme # the real test (calculator opened, see below)
primelink pr1sme udev-rule             # the udev rule for USB access without root
primelink pr1sme photos                # which step photos are present, and where they are looked for
```

`--kit DIR` picks the kit (default: Pr1sme's `~/.cache/prisme/image/out-g2/kit`, or
`$PRISME_CACHE/image/out-g2/kit`). `--prisme DIR` (or `PRISME_REPO=DIR`) is your Pr1sme checkout.
In the GUI: **🧪 Pr1sme** in the toolbar (checks, then the same guide; *Practice mode* is the
dry run).

## What `check` looks at

| Item | Fails when | Fix printed |
|---|---|---|
| user | running as root | run as your user, with the udev rule |
| system | not Linux | use a Linux computer (a live USB works) |
| kit | missing, a file differs from `SHA256SUMS`, a file is not listed, a required file is missing, or `ramboot.uu` has anything but `SDP: boot/write/jump` | rebuild: `tools/image/build.sh g2` |
| kit rules | Pr1sme's `tools/g2/check.sh` fails (with `--prisme`; `--no-rules` skips it) | do not use the kit |
| programs | `bash`, `python3` or `sha256sum` missing | install them |
| uuu | not built and `git`/`cmake`/`c++`/`pkg-config`/`make` missing (warning only if it can be built) | `tools/g2/ramboot/build-uuu.sh` |
| usb access | no udev rule for `15a2:0080` | the rule and the two `sudo` commands to install it |
| console | no rule for `0525:a4a7` and not in group `uucp`/`dialout` (warning) | the rule, or `usermod -aG` |
| disk | under 50 MiB free for reports | `--out DIR` |
| usb now | (information) what is connected: HP OS, Serial Download mode, several ROMs | |

PrimeLink only reads: it never runs `sudo`, never installs anything, never opens a USB device.

## The guided run

1. **Before you start**: battery ≥ 50 %, a data cable straight into the computer, a backup.
2. **Risks**: warranty, static electricity, the wrong pad, battery, loose cable.
3. **Open the calculator**: photos (to add), zephray's photo of the pad (linked).
4. **Serial Download mode**: short BOOT_MODE1 to ground while pressing RESET; a diagram.
5. **Waiting for the calculator**: polls USB for `15a2:0080` (120 s, `--wait`). It says so if
   the calculator started HP OS instead (`03f0:2441`) or if several ROMs are connected; on
   timeout it lists what to try and offers to look again or go back.
6. **Confirm**: what is sent (four files, sizes), the exact command; type `RAM BOOT`.
7. **RAM boot and console**: the kit is checked once more, then PrimeLink runs
   `bash <prisme>/tools/g2/ramboot/ramboot.sh --kit <kit>` in the report folder, with the
   terminal handed over. `ramboot.sh` re-runs Pr1sme's safety check, finds exactly one ROM, asks
   for `RAM BOOT` again (its own guard), runs uuu and opens the console (Ctrl-] quits). Its log
   lands in the report folder. The GUI shows this command to copy into a terminal.
8. **Report**: six short questions (only the first 4 characters of the serial number), then
   `report.md` with the answers, the kit, the device, and the log lines the guide asks for
   (`hab_status`, fuses and boot mode, I2C probes, PF1550, keypad and touch).
9. **Back to HP OS**: unplug, nothing on the pad, RESET; then open an issue on Pr1sme with
   `report.md` and the log.

Reports go to `~/.local/share/primelink/pr1sme-reports/g2-ramboot-<date>-<time>/`
(`--out DIR` to change; dry runs end in `-dry-run`).

Refusals: running as root, a kit that fails its check (re-checked right before the hand-over),
no Pr1sme checkout, not Linux, any FAIL in the checks. `--dry-run` never starts a program: the
simulated calculator appears after a few polls (`--simulate-not-found`: never) and the "RAM boot"
writes a sample log marked SIMULATED. `--yes` (dry run only) answers everything.

## Photos

The guide has four photo slots; see [pr1sme/photos/README.md](pr1sme/photos/README.md) for the
file names, what each must show and where PrimeLink looks for them.

## Code

`crates/primelink-pr1sme`: checks (`check`), kit integrity (`kit`), USB listing from sysfs or
`lsusb` output (`usb`), udev rules (`udev`), the step machine and its texts (`wizard`), the hosts
(`host`: real, and the simulated one for dry runs), the report (`report`). The CLI
(`crates/primelink-cli/src/pr1sme.rs`) and the GUI (`crates/primelink-gui/src/pr1sme.rs`) only
render it. `cargo test -p primelink-pr1sme` covers the step machine, detection parsing, the
check verdicts and a dry run end to end.
