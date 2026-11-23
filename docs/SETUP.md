# Development setup (Arch Linux)

## Packages

```bash
sudo pacman -S rustup fuse3 hidapi wireshark-qt
rustup default stable
```

For the GUI (`eframe`), a working Wayland or X11 session is enough.

## Find the calculator

Plug in the G2 (calculator on, normal mode):

```bash
lsusb | grep -i hewlett
# Bus 001 Device 012: ID 03f0:XXXX Hewlett-Packard ...
```

Write the product ID `XXXX` in [PROTOCOL.md](PROTOCOL.md).

## udev rule (USB access without root)

`packaging/70-hp-prime.rules`:

(see the file: covers PIDs `0441` and `1541`, the two normal-mode IDs known so far)

Install:

```bash
sudo cp packaging/70-hp-prime.rules /etc/udev/rules.d/
sudo udevadm control --reload
sudo udevadm trigger
# unplug + replug the calculator
ls -l /dev/hidraw*    # the Prime's node should now be accessible to you
```

## USB capture (for reverse engineering)

1. Windows VM (virt-manager) with the official HP Connectivity Kit installed.
2. Pass the calculator through to the VM (Add Hardware → USB Host Device).
3. On the host:
   ```bash
   sudo modprobe usbmon
   sudo usermod -aG wireshark $USER    # log out/in once
   # allow non-root capture of usbmon:
   sudo setfacl -m u:$USER:r /dev/usbmon*
   ```
4. Wireshark → interface `usbmonN` (N = bus number from `lsusb`).

Even though the device is passed to the VM, the host kernel still sees the traffic on
usbmon, so you can capture from Linux.

## Before testing write commands

Back up the calculator with the official Connectivity Kit (in the VM). A bug in a push
command could corrupt calculator memory.
