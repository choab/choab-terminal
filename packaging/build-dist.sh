#!/bin/sh
# Build a runnable distribution of Choab Terminal in dist/.
#
#   packaging/build-dist.sh
#
# Produces:
#   dist/choab-terminal-<version>/          portable tree, run bin/choab-terminal
#   dist/choab-terminal-<version>.tar.gz    the same tree, packed
#   dist/SHA256SUMS
set -eu

here=$(cd "$(dirname "$0")/.." && pwd)
cd "$here"

VERSION=$(sed -n 's/^pub const VERSION: &str = "\(.*\)";/\1/p' crates/core/src/config.rs)
[ -n "$VERSION" ] || { echo "cannot read VERSION" >&2; exit 1; }

NAME="choab-terminal-$VERSION"
DIST="$here/dist"
WORK=$(mktemp -d "${TMPDIR:-/tmp}/choab-dist.XXXXXX")
STAGE="$WORK/$NAME"
trap 'rm -rf "$WORK"' EXIT INT TERM

echo "==> Building choab-terminal $VERSION (release)"
sh "$here/scripts/rust-dev.sh" build --release

mkdir -p "$DIST" "$STAGE/bin" "$STAGE/layouts" "$STAGE/share/applications"

install -m 755 "$here/target/release/choab-terminal" "$STAGE/bin/choab-terminal"
cp -a examples/layouts/*.json "$STAGE/layouts/"
cp -a README.md "$STAGE/README.md"
printf '%s\n' "$VERSION" > "$STAGE/VERSION"
chmod 644 "$STAGE"/layouts/*.json "$STAGE/README.md" "$STAGE/VERSION"

cat > "$STAGE/share/applications/choab-terminal.desktop" <<'DESKTOP'
[Desktop Entry]
Type=Application
Name=Choab Terminal
GenericName=Terminal
Comment=Native terminal emulator with a folder browser, pane splits, running layouts and themes
Exec=choab-terminal %f
Icon=utilities-terminal
Terminal=false
Categories=System;TerminalEmulator;
Keywords=terminal;console;shell;layout;workspace;choab;
StartupNotify=true
StartupWMClass=choab-terminal
MimeType=inode/directory;
DESKTOP
chmod 644 "$STAGE/share/applications/choab-terminal.desktop"

cat > "$STAGE/install.sh" <<'INSTALL'
#!/bin/sh
set -eu
here=$(cd "$(dirname "$0")" && pwd)
prefix=${PREFIX:-$HOME/.local}
bindir="$prefix/bin"
appdir="$prefix/share/applications"
cfgdir="${XDG_CONFIG_HOME:-$HOME/.config}/choab-terminal/layouts"

install -d "$bindir" "$appdir" "$cfgdir"
install -m 755 "$here/bin/choab-terminal" "$bindir/choab-terminal"
sed "s|^Exec=.*|Exec=$bindir/choab-terminal %f|" "$here/share/applications/choab-terminal.desktop" \
    > "$appdir/choab-terminal.desktop"
command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database "$appdir" || true

for f in "$here"/layouts/*.json; do
    [ -e "$cfgdir/$(basename "$f")" ] || cp "$f" "$cfgdir/"
done

echo "installed: $bindir/choab-terminal"
echo "layouts:   $cfgdir"
INSTALL
chmod 755 "$STAGE/install.sh"

cat > "$STAGE/uninstall.sh" <<'UNINSTALL'
#!/bin/sh
set -eu
prefix=${PREFIX:-$HOME/.local}
rm -f "$prefix/bin/choab-terminal" \
      "$prefix/share/applications/choab-terminal.desktop"
echo "uninstalled from $prefix (kept ~/.config/choab-terminal)"
UNINSTALL
chmod 755 "$STAGE/uninstall.sh"

rm -rf "$DIST/$NAME" "$DIST/$NAME.tar.gz"
cp -a "$STAGE" "$DIST/$NAME"
tar -C "$WORK" -czf "$DIST/$NAME.tar.gz" "$NAME"
(cd "$DIST" && sha256sum "$NAME.tar.gz" > SHA256SUMS)

echo "==> Built:"
ls -lh "$DIST/$NAME.tar.gz" "$DIST/SHA256SUMS"
