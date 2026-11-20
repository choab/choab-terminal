#!/bin/sh
# Build a runnable distribution of Grove in dist/.
#
#   packaging/build-dist.sh
#
# Produces:
#   dist/grove-terminal-<version>/          portable tree, run bin/grove
#   dist/grove-terminal-<version>.tar.gz    the same tree, packed
#   dist/grove-<version>-1.<dist>.noarch.rpm  when rpmbuild is available
#   dist/SHA256SUMS
#
# Staging happens in a temporary directory on purpose: the repository may live
# on a filesystem where chmod is a no-op (NTFS/FAT), and the tarball/rpm should
# still carry proper file modes.
set -eu

here=$(cd "$(dirname "$0")/.." && pwd)
cd "$here"

VERSION=$(sed -n 's/^VERSION = "\(.*\)"/\1/p' python-ref/grove/config.py)
[ -n "$VERSION" ] || { echo "cannot read VERSION" >&2; exit 1; }

NAME="grove-terminal-$VERSION"
DIST="$here/dist"
WORK=$(mktemp -d "${TMPDIR:-/tmp}/grove-dist.XXXXXX")
STAGE="$WORK/$NAME"
trap 'rm -rf "$WORK"' EXIT INT TERM

mkdir -p "$DIST" "$STAGE/bin" "$STAGE/lib/grove" "$STAGE/layouts" \
         "$STAGE/share/applications"

echo "==> grove-terminal $VERSION (staging in $WORK)"

# -- python package ------------------------------------------------------
cp -a python-ref/grove/*.py "$STAGE/lib/grove/"
cp -a python-ref/grove/style.css "$STAGE/lib/grove/"
find "$STAGE/lib" -name '__pycache__' -type d -prune -exec rm -rf {} +
find "$STAGE/lib" -name '*.pyc' -delete
find "$STAGE/lib" -type f -exec chmod 644 {} +
chmod 755 "$STAGE/lib/grove"

# -- launcher ------------------------------------------------------------
cat > "$STAGE/bin/grove" <<'LAUNCHER'
#!/bin/sh
# Grove - terminals, panes and layouts in one window.
# Runs the copy of the app that sits next to this script (portable tree) or the
# one a package installed under <prefix>/lib/grove-terminal.
self=$0
while [ -L "$self" ]; do
    target=$(readlink "$self")
    case $target in
        /*) self=$target ;;
        *) self=$(dirname "$self")/$target ;;
    esac
done
root=$(cd "$(dirname "$self")/.." && pwd)
for candidate in "$root/lib" "$root/lib/grove-terminal"; do
    if [ -d "$candidate/grove" ]; then
        exec env PYTHONPATH="$candidate${PYTHONPATH:+:$PYTHONPATH}" python3 -m grove "$@"
    fi
done
printf 'grove: cannot find its python package (looked in %s/lib)\n' "$root" >&2
exit 1
LAUNCHER
chmod 755 "$STAGE/bin/grove"

# -- examples, docs, desktop entry --------------------------------------
cp -a examples/layouts/*.json "$STAGE/layouts/"
cp -a python-ref/README-grove.md "$STAGE/README.md"
printf '%s\n' "$VERSION" > "$STAGE/VERSION"
chmod 644 "$STAGE"/layouts/*.json "$STAGE/README.md" "$STAGE/VERSION"

cat > "$STAGE/share/applications/grove.desktop" <<'DESKTOP'
[Desktop Entry]
Type=Application
Name=Grove
GenericName=Terminal
Comment=Terminals with a folder browser, pane splits, running layouts and themes
Icon=utilities-terminal
Terminal=false
Categories=System;TerminalEmulator;
Keywords=terminal;console;shell;layout;workspace;grove;
StartupNotify=true
StartupWMClass=grove
MimeType=inode/directory;
DESKTOP
chmod 644 "$STAGE/share/applications/grove.desktop"

# -- install / uninstall helpers ----------------------------------------
cat > "$STAGE/install.sh" <<'INSTALL'
#!/bin/sh
# Install this Grove build for the current user:
#   ./install.sh                     -> ~/.local (bin, lib, desktop entry, layouts)
#   PREFIX=/usr/local ./install.sh   -> somewhere else
set -eu
here=$(cd "$(dirname "$0")" && pwd)
prefix=${PREFIX:-$HOME/.local}
bindir="$prefix/bin"
libdir="$prefix/lib/grove-terminal"
appdir="$prefix/share/applications"
cfgdir="${XDG_CONFIG_HOME:-$HOME/.config}/grove/layouts"

install -d "$bindir" "$libdir" "$appdir" "$cfgdir"
rm -rf "$libdir/grove"
cp -a "$here/lib/grove" "$libdir/"
install -m 755 "$here/bin/grove" "$bindir/grove"
sed "s|^Exec=.*|Exec=$bindir/grove %f|" "$here/share/applications/grove.desktop" \
    > "$appdir/grove.desktop"
command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database "$appdir" || true

for f in "$here"/layouts/*.json; do
    [ -e "$cfgdir/$(basename "$f")" ] || cp "$f" "$cfgdir/"
done

echo "installed: $bindir/grove"
echo "layouts:   $cfgdir (examples added, existing files kept)"
echo "run it:    $bindir/grove"
INSTALL

cat > "$STAGE/uninstall.sh" <<'UNINSTALL'
#!/bin/sh
# Remove the files install.sh put in $PREFIX (defaults to ~/.local).
set -eu
prefix=${PREFIX:-$HOME/.local}
rm -f "$prefix/bin/grove" "$prefix/share/applications/grove.desktop"
rm -rf "$prefix/lib/grove-terminal"
echo "removed Grove from $prefix (your ~/.config/grove is untouched)"
UNINSTALL
chmod 755 "$STAGE/install.sh" "$STAGE/uninstall.sh"

# -- portable tree + tarball --------------------------------------------
echo "==> tarball"
rm -rf "$DIST/$NAME"
cp -a "$STAGE" "$DIST/$NAME"
tar -C "$WORK" -czf "$DIST/$NAME.tar.gz" "$NAME"

# -- rpm (optional) ------------------------------------------------------
if command -v rpmbuild >/dev/null 2>&1; then
    echo "==> rpm"
    top="$WORK/rpm"
    mkdir -p "$top"/{BUILD,RPMS,SOURCES,SPECS,SRPMS}
    tar -C "$WORK" -czf "$top/SOURCES/$NAME.tar.gz" "$NAME"
    dist_tag=$(rpm --eval '%{?dist}' 2>/dev/null || true)
    [ -n "$dist_tag" ] || dist_tag=".local"
    cat > "$top/SPECS/grove-terminal.spec" <<SPEC
Name:           grove-terminal
Version:        $VERSION
Release:        1$dist_tag
Summary:        Terminal with a folder browser, pane splits, running layouts and themes
License:        MIT
BuildArch:      noarch
URL:            https://github.com/choab/grove-terminal
Source0:        %{name}-%{version}.tar.gz
Requires:       python3 >= 3.10
Requires:       python3-gobject
Requires:       gtk4
Requires:       libadwaita
Requires:       vte291-gtk4
Recommends:     xdg-utils

%description
Grove is a GTK4 terminal: a folder browser in the sidebar, browser style tabs,
resizable panes, layout files describing terminals/placement/commands, a visual
layout editor, 21 themes and a list of running layouts you can switch between.

%prep
%setup -q -n $NAME

%build

%install
mkdir -p %{buildroot}%{_prefix}/lib/grove-terminal %{buildroot}%{_bindir} \\
         %{buildroot}%{_datadir}/applications %{buildroot}%{_datadir}/doc/grove-terminal \\
         %{buildroot}%{_datadir}/grove-terminal/layouts
cp -a lib/grove %{buildroot}%{_prefix}/lib/grove-terminal/
install -m 755 bin/grove %{buildroot}%{_bindir}/grove
sed "s|^Exec=.*|Exec=%{_bindir}/grove %f|" share/applications/grove.desktop \\
    > %{buildroot}%{_datadir}/applications/grove.desktop
install -m 644 README.md %{buildroot}%{_datadir}/doc/grove-terminal/README.md
cp -a layouts/*.json %{buildroot}%{_datadir}/grove-terminal/layouts/

%files
%{_bindir}/grove
%{_prefix}/lib/grove-terminal
%{_datadir}/applications/grove.desktop
%{_datadir}/doc/grove-terminal/README.md
%{_datadir}/grove-terminal/layouts

%changelog
* $(date '+%a %b %d %Y') Grove <grove@localhost> - $VERSION-1
- build $VERSION
SPEC
    rpmbuild -bb --quiet --define "_topdir $top" "$top/SPECS/grove-terminal.spec" >/dev/null
    cp "$top"/RPMS/noarch/*.rpm "$DIST/" 2>/dev/null || true
fi

# -- checksums -----------------------------------------------------------
echo "==> checksums"
( cd "$DIST"
  sha256sum "$NAME.tar.gz" > SHA256SUMS
  for rpm in ./*.rpm; do
      [ -e "$rpm" ] && sha256sum "${rpm#./}" >> SHA256SUMS
  done ) || true

echo
echo "dist/ contents:"
ls -1 "$DIST" | sed 's/^/  /'
echo
echo "run it:      $DIST/$NAME/bin/grove"
echo "or install:  $DIST/$NAME/install.sh   (installs into ~/.local)"
echo "or package:  sudo dnf install $DIST/*.rpm"
