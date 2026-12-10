# Connectivity Kit parity

Feature list taken from the official *HP Connectivity Kit User Guide* (2nd edition, 2016,
shipped inside Connectivity Kit 2.4.2) and checked against PrimeLink.

Legend: ✅ done · 🟡 partly · ❌ missing, protocol known · ❓ missing, protocol must be captured
from the official kit · ⛔ needs the HP Wireless Kit hardware (out of scope for now)

## Calculator (right-click menu on the calculator)

| Kit feature | PrimeLink | Notes |
|---|---|---|
| Get screen capture (copy / save) | ✅ | GUI: Save PNG, Copy to clipboard, 4 formats |
| Backup | 🟡 | PrimeLink writes a folder tree; the kit writes a **zip**. Zip import/export ❌ |
| Restore | 🟡 | from a PrimeLink folder; from a kit zip ❌. The kit restores *everything*; PrimeLink sends the files (settings objects included), effect on a full restore unverified |
| Clone from here / to here | ✅ | GUI: Backup → Clone to another calculator; CLI: `primelink clone --to`. Tested with simulated calculators only |
| Properties (software version and date) | 🟡 | version string shown; date and meaning of the other info fields ❓ |
| Refresh | ✅ | |
| Rename calculator | ❓ | name is in the info reply; how the kit sets it ❓ |
| Preferences (Home settings, pages 1-2) | ❓ | settings live in `calc.hpsettings`; format ❓ |

## Content tree and objects

| Kit feature | PrimeLink | Notes |
|---|---|---|
| Browse: Application Library, Programs, Notes, Lists, Matrices, Exam configurations | ✅ | |
| Browse: Real, Complex, Variables, CAS Vars | 🟡 | likely inside `calc.hpvars` / settings objects; format ❓ |
| Drag and drop computer → calculator | ✅ | GUI, folder mount |
| Drag and drop calculator → computer | 🟡 | Save to computer, backup, folder mount; no drag out of the GUI |
| Drag a whole calculator to the desktop (folder of everything) | ✅ | = Backup |
| Delete object / clear built-in object / reset app | ❓ | |
| Send to class | 🟡 | over USB: "Send to all calculators" (Computer pane right-click, CLI `push --all`), each checked; wireless class ⛔ |
| Content pane (working folder on the computer) | ✅ | Computer tab: working folder (remembered), open/edit/save `.ppl`/`.txt`, send |

## Editors

| Kit editor | PrimeLink | Notes |
|---|---|---|
| Programs (create, edit, save to calculator) | ✅ | syntax highlighting; the kit's syntax check ❓ |
| Notes | 🟡 | plain text only; rich-text formatting ❓ |
| Real variables A-Z, θ | ❓ | |
| Complex variables Z0-Z9 | ❓ | |
| Lists L0-L9 | ❌ | object format to decode from samples (no kit needed) |
| Matrices M0-M9 | ❌ | same |
| App content (files, icon, background) | 🟡 | apps send as one object (app + note + program source), confirmed on a G2; extra files (Python, icon) ❓ |
| Exam-mode configurations | ❓ | type `0B` objects (e.g. `Custom Mode`); format ❓ |

## Software update

| Kit feature | PrimeLink | Notes |
|---|---|---|
| Update Calculator (firmware) | ❓ | see [FIRMWARE.md](FIRMWARE.md); the kit bundles the firmware |

## Messages

| Kit feature | PrimeLink | Notes |
|---|---|---|
| Send message to a calculator | 🟡 | `F2` is accepted; should appear in the calculator's Message Center (not checked) |
| Receive replies, help flags | ⛔ | |

## Classroom (HP Wireless Kit)

Monitor window, projecting a student's screen, polls, proctor mode, exam mode start/stop for
the class, quick messages, help flags, wireless network setup: ⛔. Several of these may also
work over USB with one calculator (start/stop exam mode, sending an exam configuration);
to be checked in captures.

## How the ❓ items get done

Run the official kit under Wine on Linux with the calculator connected, do one action at a
time (delete a program, rename the calculator, send an exam config, change a setting, open the
real-variable editor and save, start a firmware update **only to the version already
installed**), and record the USB traffic. See [PROTOCOL.md](PROTOCOL.md#how-to-reverse-a-feature).
