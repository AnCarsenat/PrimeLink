#!/usr/bin/env python3
"""Build PLEDIT.hpapp: the editor as an HP Prime app (Apps library, Start key).

An app object is three sections, each a u32 big-endian length then the bytes:
the app data (app-template.bin, a plain app definition), the note (UTF-16, NUL)
and the program source (UTF-16, NUL). The calculator compiles the source itself.
Send it with:  primelink push ppl/PLEDIT.hpapp

With --appdir DIR it also writes DIR/PLEDIT.hpappdir/ (PLEDIT.hpapp,
PLEDIT.hpappnote, PLEDIT.hpappprgm), the Connectivity Kit layout that
PrimeLink's community browser sends as an app.
"""
import pathlib
import sys

here = pathlib.Path(__file__).resolve().parent
src = (here / "PLEDIT.ppl").read_text(encoding="utf-8")

# Inside the app the editor is started by START(); keep it out of the global
# namespace so it does not clash with a PLEDIT program on the calculator.
assert "EXPORT PLEDIT()" in src
src = src.replace("EXPORT PLEDIT()", "PV_MAIN()")
src += """
// App entry: Apps library or Start key
START()
BEGIN
 PV_MAIN();
 STARTVIEW(-1,1);
END;
"""

note = "PLEDIT: code editor for HP Prime programs.\nStart the app, pick a program. Press Help in the editor for the keys.\nPart of PrimeLink, GPL-3.0."


def utf16z(text):
    return text.replace("\r\n", "\n").encode("utf-16-le") + b"\0\0"


out = b""
for part in [(here / "app-template.bin").read_bytes(), utf16z(note), utf16z(src)]:
    out += len(part).to_bytes(4, "big") + part
(here / "PLEDIT.hpapp").write_bytes(out)
print(f"wrote {here / 'PLEDIT.hpapp'} ({len(out)} bytes)")

if "--appdir" in sys.argv:
    d = pathlib.Path(sys.argv[sys.argv.index("--appdir") + 1]) / "PLEDIT.hpappdir"
    d.mkdir(parents=True, exist_ok=True)
    (d / "PLEDIT.hpapp").write_bytes((here / "app-template.bin").read_bytes())
    (d / "PLEDIT.hpappnote").write_bytes(utf16z(note))
    (d / "PLEDIT.hpappprgm").write_bytes(utf16z(src))
    print(f"wrote {d}/")
