# Sharing programs

PrimeLink's **Community** view (GUI) and `primelink community` (CLI) list programs from two
places, with no account needed to browse or download:

| Source | What | How it is found |
|---|---|---|
| [hpcalc.org](https://www.hpcalc.org/prime/) | the long-running HP calculator archive (~980 Prime entries) | its listing page |
| GitHub | repositories tagged with the topic **`hp-prime`** | GitHub search (about 10 searches a minute without an account) |

## What gets sent

An entry is downloaded into memory and looked through. PrimeLink lists what can go to a
calculator and marks whether you can **review** it (read the source) before sending:

| Found | Sent as | Reviewable |
|---|---|---|
| `.ppl`, `.hpppl`, `.prgm`, `.pas`, or `.txt` that looks like PPL | program (UTF-16 on the calculator) | yes |
| other `.txt` | note | yes |
| `.hpprgm` (Connectivity Kit export) with its source inside | program, **source extracted** (confirmed on a Prime G2) | yes |
| `.hpprgm` with compiled code only | **can't be sent yet** (the G2 discards compiled code sent this way) | — |
| `NAME.hpappdir/` whose program has source (or no program) | one app object: app + note + program (accepted by a Prime G2) | if its program is text |
| app with a compiled-only program, or with Python/other files | **can't be sent yet** (encoding of app files unknown) | — |
| file without extension that isn't text | compiled program for jailbroken calculators | no |

Zip files inside a download are opened too (one level). README, LICENSE and similar files are
ignored. When an archive has a Connectivity Kit export *and* its source, only the source is
offered.

Items that can't be sent yet are shown with the reason and can't be selected. Things that can't be reviewed are never pre-selected, and the GUI asks you to confirm you
trust the author before sending them. Everything sent is checked on the calculator afterwards.

## Share your own

**GUI:** Community → *Share my programs…*, add files, pick a repository name, confirm.
**CLI:** `primelink share MyGame.ppl Helper.ppl --repo hp-prime-mygame -d "A game"`

With the [GitHub CLI](https://cli.github.com/) installed and logged in (`gh auth login`),
PrimeLink creates a **public** repository on your account with your files and a README, and
tags it `hp-prime` and `hp-prime-program`. Without it, PrimeLink shows the steps to do the
same on github.com:

1. Create a public repository at <https://github.com/new>.
2. Upload your files (`.ppl` source is best: others can read it before sending).
3. Add the topics `hp-prime` and `hp-prime-program` (gear icon next to *About*).

Any repository with the `hp-prime` topic shows up, made with PrimeLink or not.
`hp-prime-program` marks repositories that contain programs to send, as opposed to tools
such as emulators or editors.

## CLI

```bash
primelink community list 2048                 # search both sources
primelink community list --source github
primelink community show hpcalc:games/bejeweled
primelink community get hpcalc:games/bejeweled --send          # readable items only
primelink community get gh:owner/repo --output ./downloads     # save, don't send
primelink community get gh:owner/repo --send --include-unreviewed
```

Gists are not used: they can't carry topics and GitHub offers no way to search them.
