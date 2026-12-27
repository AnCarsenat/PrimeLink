#!/usr/bin/env bash
# Build dist/PrimeLink-<version>-x86_64.AppImage (GUI entry point, CLI via --cli or a `primelink`
# symlink; see packaging/appimage/AppRun).
#
#   packaging/build-appimage.sh
#
# Environment:
#   PRIMELINK_BIN_DIR   use already built binaries from this directory instead of running cargo
#   APPIMAGE_TOOLS_DIR  where appimagetool and the runtime are downloaded (default .appimage-tools/)
#   SOURCE_DATE_EPOCH   timestamp for all files in the image (default: last commit time)
#
# The tools are pinned releases from github.com/AppImage, checked against their SHA-256.
# Only glibc and libudev are taken from the host, so the AppImage runs on systems with a glibc at
# least as new as the build machine's (build on an older distro, e.g. CI's Ubuntu, for wider reach).
set -euo pipefail

cd "$(dirname "$0")/.."
ROOT=$PWD
ARCH=x86_64

APPIMAGETOOL_URL=https://github.com/AppImage/appimagetool/releases/download/1.9.1/appimagetool-x86_64.AppImage
APPIMAGETOOL_SHA256=ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0
RUNTIME_URL=https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64
RUNTIME_SHA256=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d

TOOLS=${APPIMAGE_TOOLS_DIR:-$ROOT/.appimage-tools}
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n1)
OUT=$ROOT/dist/PrimeLink-$VERSION-$ARCH.AppImage
APPDIR=$ROOT/dist/PrimeLink.AppDir
export SOURCE_DATE_EPOCH=${SOURCE_DATE_EPOCH:-$(git log -1 --format=%ct 2>/dev/null || date +%s)}

fetch() { # url sha256 dest
    local url=$1 sha=$2 dest=$3
    if [[ -f $dest ]] && echo "$sha  $dest" | sha256sum -c --status; then
        return
    fi
    echo "downloading $url"
    mkdir -p "$(dirname "$dest")"
    curl -fsSL --proto '=https' --tlsv1.2 -o "$dest.part" "$url"
    if ! echo "$sha  $dest.part" | sha256sum -c --status; then
        echo "checksum mismatch for $url" >&2
        rm -f "$dest.part"
        exit 1
    fi
    mv -f "$dest.part" "$dest"
    chmod +x "$dest"
}

fetch "$APPIMAGETOOL_URL" "$APPIMAGETOOL_SHA256" "$TOOLS/appimagetool-$ARCH.AppImage"
fetch "$RUNTIME_URL" "$RUNTIME_SHA256" "$TOOLS/runtime-$ARCH"
# Run appimagetool unpacked: needs no FUSE (CI containers) and leaves nothing in /tmp.
TOOL=$TOOLS/appimagetool-$ARCH/AppRun
if [[ ! -x $TOOL || $TOOLS/appimagetool-$ARCH.AppImage -nt $TOOL ]]; then
    rm -rf "$TOOLS/appimagetool-$ARCH" "$TOOLS/squashfs-root"
    (cd "$TOOLS" && "./appimagetool-$ARCH.AppImage" --appimage-extract >/dev/null)
    mv "$TOOLS/squashfs-root" "$TOOLS/appimagetool-$ARCH"
fi

if [[ -n ${PRIMELINK_BIN_DIR:-} ]]; then
    BIN=$PRIMELINK_BIN_DIR
else
    cargo build --release --locked -p primelink-cli -p primelink-gui
    BIN=${CARGO_TARGET_DIR:-$ROOT/target}/release
fi

rm -rf "$APPDIR"
install -Dm755 "$BIN/primelink" "$APPDIR/usr/bin/primelink"
install -Dm755 "$BIN/primelink-gui" "$APPDIR/usr/bin/primelink-gui"
install -Dm755 packaging/appimage/AppRun "$APPDIR/AppRun"
install -Dm644 packaging/appimage/primelink.desktop "$APPDIR/primelink.desktop"
install -Dm644 packaging/appimage/primelink.desktop "$APPDIR/usr/share/applications/primelink.desktop"
install -Dm644 packaging/appimage/primelink.png "$APPDIR/primelink.png"
install -Dm644 packaging/appimage/primelink.png "$APPDIR/usr/share/icons/hicolor/256x256/apps/primelink.png"
ln -s primelink.png "$APPDIR/.DirIcon"
for f in README.md LICENSE packaging/70-hp-prime.rules packaging/71-pr1sme-g2.rules docs/PR1SME.md; do
    install -Dm644 "$f" "$APPDIR/usr/share/doc/primelink/$(basename "$f")"
done
# Photos of the Pr1sme G2 guide, once added (docs/pr1sme/photos/README.md).
for f in docs/pr1sme/photos/*.jpg docs/pr1sme/photos/*.jpeg docs/pr1sme/photos/*.png; do
    if [ -f "$f" ]; then install -Dm644 "$f" "$APPDIR/usr/share/primelink/pr1sme-photos/$(basename "$f")"; fi
done
# Same timestamps every build, so the image is reproducible.
find "$APPDIR" -exec touch -h -d "@$SOURCE_DATE_EPOCH" {} +

mkdir -p "$(dirname "$OUT")"
rm -f "$OUT"
ARCH=$ARCH "$TOOL" --no-appstream --runtime-file "$TOOLS/runtime-$ARCH" "$APPDIR" "$OUT"
(cd "$(dirname "$OUT")" && sha256sum "$(basename "$OUT")" > "$(basename "$OUT").sha256")
echo "built $OUT ($(du -h "$OUT" | cut -f1))"
