# Photos for the Pr1sme G2 guide

`primelink pr1sme ramboot` and the GUI's **🧪 Pr1sme** page show these photos at the steps
below. Until a file exists, the CLI prints `[photo to add: …]` and the GUI draws a labelled
placeholder of the same name.

Only photos **taken for this project** (our own calculator, our own camera) go here. Do not copy
third-party photos (zephray's BOOT_MODE1 photo is linked, not copied).

| File | Step | What it must show |
|---|---|---|
| `g2-01-back-cover.jpg` | 3. Open the calculator | The back of the G2 with every screw and clip of the cover marked |
| `g2-02-board-overview.jpg` | 3. Open the calculator | The whole board after opening, battery still connected, with the BOOT_MODE1 area and the RESET button circled |
| `g2-03-boot-mode1-pad.jpg` | 4. Serial Download mode | Close-up of the BOOT_MODE1 pad and the ground point it is shorted to, tweezers in place if possible |
| `g2-04-reset-button.jpg` | 4. Serial Download mode | The RESET button, and how to press it while holding the short |

`.jpg`, `.jpeg` or `.png` are all accepted under the same name (e.g. `g2-03-boot-mode1-pad.png`).
Keep each under about 500 KB and 1600 px wide; crop out serial numbers.

Where PrimeLink looks, first match wins (`primelink pr1sme photos` lists it):

1. `$PRIMELINK_PR1SME_PHOTOS`
2. `pr1sme-photos/` next to the `primelink` program
3. `../share/primelink/pr1sme-photos/` relative to the program (AppImage, system installs)
4. `~/.local/share/primelink/pr1sme-photos/` (your data folder)
5. this folder, in a development build
