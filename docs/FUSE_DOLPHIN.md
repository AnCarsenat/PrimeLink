# Virtual filesystem and Dolphin integration

> **Status:** implemented in `crates/primelink-fs`, run with `primelink mount <dir>`.
> Layout and conversions (see `crates/primelink-fs/src/view.rs`):
>
> | Object | File |
> |---|---|
> | Program (source) | `Programs/NAME.ppl`, UTF-8 (calculator stores UTF-16LE, converted both ways) |
> | Program (not valid text, e.g. compiled code on a jailbroken calc) | `Programs/NAME`, no extension, raw bytes |
> | Note | `Notes/NAME.txt`, UTF-8 |
> | App program / app note / app | `Apps/NAME.ppl` / `.txt` / `.hpapp` |
> | Lists, matrices, complex, reals | `Variables/NAME.hplist` etc. |
> | Settings, exam config | `System/` |
>
> Editor saves work: temp files (dotfiles, `~`, `.swp`, Qt's `NAME.ppl.XXXXXX`) stay local
> until renamed onto a real name, which sends the file. Other names in the wrong folder are
> refused (`EINVAL`). Objects on the calculator can't be deleted or renamed (protocol unknown).
> Files are sent on close; an empty buffer is only sent on the final close, because shells
> close a freshly created file once before writing to it. A failed send keeps the file
> marked changed so the next close/fsync retries. Files over 32 MiB are refused (`EFBIG`).
> Not yet: Places entry, GUI auto-mount, re-reading after an unplug. Notes are treated as
> plain UTF-16 text; the Prime's rich-text formatting, if stored in the payload, is unverified.

Goal: while PrimeLink runs and the calculator is connected, the calculator shows up as a
folder in Dolphin. Copying files in sends them, copying out receives them.

## Approach: FUSE (`fuser` crate)

Why FUSE and not a KIO worker:

- Works in every file manager and terminal, not just KDE
- Pure Rust (`fuser`), no C++/Qt
- A KIO worker (`hpprime:/`) stays an option for later, for nicer integration

Requirements: `fuse3` package (Arch: `sudo pacman -S fuse3`), user in no special group needed
on modern kernels.

## Mountpoint

Default: `~/HPPrime` (configurable). Alternatives considered:
- `$XDG_RUNTIME_DIR/primelink/<calc-name>`: clean, but hidden from users
- `/run/media/$USER/...`: needs root, no

Created on mount if missing, removed on unmount if empty.

## Directory layout

```
~/HPPrime/
├── info.txt              # read-only: name, firmware, serial, free memory
├── screenshot.png        # read-only: fresh screenshot generated on open()
├── Programs/
│   ├── Foo.hpprgm
│   └── Bar.hpprgm
├── Apps/
│   └── MyApp.hpappdir    # file or directory, decide after decoding the format
└── Notes/
    └── Todo.hpnote
```

`screenshot.png` and `info.txt` are virtual files that make the mount useful on its own
(open the screenshot straight from Dolphin).

## FUSE operations

| Op | Behavior |
|---|---|
| `lookup`, `getattr` | From cached listing. Size of files unknown until pulled, report cached or estimated size |
| `readdir` | Cached listing, refreshed if older than N seconds or after a write |
| `open` (read) | Pull file from calculator into memory buffer |
| `read` | Serve from buffer |
| `create`, `write` | Buffer in memory |
| `flush` / `release` | If buffer is dirty: validate format, push to calculator, refresh listing |
| `unlink` | Delete on calculator (if protocol supports it, else `EPERM`) |
| `rename` | Pull + push under new name + delete, or `ENOSYS` at first |
| `mkdir`, `chmod`, `symlink` | `EPERM` |

Pushing on `release` means errors (calculator full, bad file) can't always be returned to
Dolphin. Return them from `flush` when possible, and also show a notification
(`notify-rust` crate) in the GUI.

Only accept known extensions in `Programs/`, `Apps/`, `Notes/`. Reject others with `EINVAL`.

## Size problem

`getattr` must return a size, but sizes may be unknown until the file is pulled. Options:
1. Use the size from the file listing if the protocol gives it (best)
2. Report 0 and set `direct_io` so the kernel reads until EOF (works for `cp`, Dolphin OK)
3. Pull every file on mount (slow)

Pick after decoding the listing reply.

## Keeping Dolphin responsive

USB is slow, and Dolphin likes to generate previews and read metadata.

- Cache listings and file content (invalidate on write / reconnect)
- Mark the mount as non-local so KIO skips previews: mount option `fsname=primelink`,
  `subtype=primelink`. Dolphin's "show previews for remote files" is off by default, and FUSE
  mounts not under a local disk usually count as remote. Verify.
- Never block a FUSE thread forever: timeouts on device requests, return `EIO`

## Showing it in Dolphin's sidebar

FUSE mounts don't always appear under "Devices". To get a sidebar entry:

1. **Places bookmark**: on mount, add an entry to `~/.local/share/user-places.xbel`
   (XBEL XML, the file Dolphin uses for Places). Remove it on unmount. Mark our entry with a
   custom metadata key (for example `<ID>primelink</ID>`) so we only ever remove our own.
   Dolphin reloads the file when it changes. Verify on Plasma 6.
2. **Open button**: GUI "Open in Dolphin" runs `xdg-open ~/HPPrime`.

Backup `user-places.xbel` before the first write, and edit it with a real XML parser
(`quick-xml`), never string replacement.

## Lifecycle

```
calculator connected ─▶ (auto-mount enabled?) ─▶ spawn_mount2 ─▶ add Places entry
calculator unplugged ─▶ return EIO on pending ops ─▶ drop session (unmount) ─▶ remove entry
app exit / Ctrl-C    ─▶ same as unplugged
app crash            ─▶ stale mount: on next start, detect it and run `fusermount3 -u`
```

Use `MountOption::AutoUnmount` so the kernel cleans up if the process dies.
