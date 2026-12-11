#!/bin/sh
# Package the staged release tree into .deb / .rpm / .flatpak.
#
#   sh packaging/build-dist.sh                 # stage + tarball first
#   sh packaging/build-packages.sh deb         # dist/choab-terminal_<ver>_<arch>.deb
#   sh packaging/build-packages.sh rpm         # dist/choab-terminal-<ver>-1.<arch>.rpm
#   sh packaging/build-packages.sh flatpak     # dist/io.github.choab.ChoabTerminal-<ver>-<arch>.flatpak
#   sh packaging/build-packages.sh all
#
# Every package is assembled from the same staged tree (dist/choab-terminal-<ver>),
# so the binary inside the .deb, the .rpm and the Flatpak bundle is byte-identical
# to the one in the tarball.
set -eu

here=$(cd "$(dirname "$0")/.." && pwd)
cd "$here"

VERSION=$(sed -n 's/^pub const VERSION: &str = "\(.*\)";/\1/p' crates/core/src/config.rs)
[ -n "$VERSION" ] || { echo "cannot read VERSION" >&2; exit 1; }

NAME="choab-terminal-$VERSION"
STAGE="$here/dist/$NAME"
DIST="$here/dist"
WORK=$(mktemp -d "${TMPDIR:-/tmp}/choab-pkg.XXXXXX")
trap 'rm -rf "$WORK"' EXIT INT TERM

APP_ID=io.github.choab.ChoabTerminal
MAINTAINER="choab <choab@users.noreply.github.com>"
HOMEPAGE="https://github.com/choab/choab-terminal"

[ -d "$STAGE" ] || { echo "missing $STAGE — run packaging/build-dist.sh first" >&2; exit 1; }

arch=$(dpkg --print-architecture 2>/dev/null || true)
[ -n "$arch" ] || arch=$(uname -m | sed 's/^x86_64$/amd64/; s/^aarch64$/arm64/')

flatpak_arch=$(uname -m)
case $flatpak_arch in
    x86_64|aarch64) ;;
    *) flatpak_arch=x86_64 ;;
esac

# Shared file layout of the staged tree, installed under $1 as a prefix.
install_tree() {
    prefix=$1
    install -d "$prefix/bin" \
               "$prefix/share/applications" \
               "$prefix/share/icons/hicolor/scalable/apps" \
               "$prefix/share/metainfo" \
               "$prefix/share/choab-terminal/layouts"
    install -m 755 "$STAGE/bin/choab-terminal" "$prefix/bin/choab-terminal"
    ln -sf choab-terminal "$prefix/bin/choab"
    ln -sf choab-terminal "$prefix/bin/grove"
    install -m 644 "$STAGE/share/applications/$APP_ID.desktop" "$prefix/share/applications/$APP_ID.desktop"
    install -m 644 "$STAGE/share/icons/hicolor/scalable/apps/choab-terminal.svg" \
                   "$prefix/share/icons/hicolor/scalable/apps/choab-terminal.svg"
    install -m 644 "$STAGE/share/icons/hicolor/scalable/apps/$APP_ID.svg" \
                   "$prefix/share/icons/hicolor/scalable/apps/$APP_ID.svg"
    install -m 644 "$STAGE/share/metainfo/$APP_ID.metainfo.xml" "$prefix/share/metainfo/$APP_ID.metainfo.xml"
    install -m 644 "$STAGE"/layouts/*.json "$prefix/share/choab-terminal/layouts/"
}

# ---------------------------------------------------------------------- .deb
build_deb() {
    command -v dpkg-deb >/dev/null 2>&1 || { echo "dpkg-deb missing — skipping .deb" >&2; return 0; }
    root="$WORK/deb"
    install_tree "$root/usr"

    docdir="$root/usr/share/doc/choab-terminal"
    install -d "$docdir"
    install -m 644 "$STAGE/README.md" "$docdir/README.md"
    install -m 644 "$here/packaging/deb/copyright" "$docdir/copyright"
    sed "s|@VERSION@|$VERSION|g" "$here/packaging/deb/changelog.in" \
        | gzip -9n -c > "$docdir/changelog.Debian.gz"
    chmod 644 "$docdir/changelog.Debian.gz"

    install -d "$root/DEBIAN"
    size=$(du -sk "$root/usr" | cut -f1)
    sed -e "s|@VERSION@|$VERSION|g" \
        -e "s|@ARCH@|$arch|g" \
        -e "s|@INSTALLED_SIZE@|$size|g" \
        "$here/packaging/deb/control.in" > "$root/DEBIAN/control"
    install -m 755 "$here/packaging/deb/postinst" "$root/DEBIAN/postinst"
    install -m 755 "$here/packaging/deb/postrm" "$root/DEBIAN/postrm"

    out="$DIST/choab-terminal_${VERSION}_${arch}.deb"
    rm -f "$out"
    dpkg-deb --root-owner-group -Zxz --build "$root" "$out" >/dev/null
    echo "==> deb:     $out"
}

# ---------------------------------------------------------------------- .rpm
build_rpm() {
    command -v rpmbuild >/dev/null 2>&1 || { echo "rpmbuild missing — skipping .rpm" >&2; return 0; }
    top="$WORK/rpm"
    install -d "$top/SOURCES" "$top/SPECS" "$top/BUILD" "$top/BUILDROOT" "$top/RPMS" "$top/SRPMS"
    cp -a "$DIST/$NAME.tar.gz" "$top/SOURCES/$NAME.tar.gz"
    rpmbuild -bb "$here/packaging/rpm/choab-terminal.spec" \
        --define "_topdir $top" \
        --define "_version $VERSION" \
        --define "debug_package %{nil}" \
        --define "use_source_date_epoch_as_buildtime 1" \
        --define "clamp_mtime_to_source_date_epoch 1" \
        >"$WORK/rpmbuild.log" 2>&1 || {
            echo "rpmbuild failed:" >&2
            tail -25 "$WORK/rpmbuild.log" >&2
            return 1
        }
    rpmfile=$(find "$top/RPMS" -name '*.rpm' | head -n1)
    [ -n "$rpmfile" ] || { echo "rpmbuild produced no rpm" >&2; return 1; }
    cp -a "$rpmfile" "$DIST/"
    echo "==> rpm:     $DIST/$(basename "$rpmfile")"
}

# ------------------------------------------------------------------ flatpak
build_flatpak() {
    command -v flatpak >/dev/null 2>&1 || { echo "flatpak missing — skipping Flatpak" >&2; return 0; }

    runtime_branch=${CHOAB_FLATPAK_RUNTIME_BRANCH:-48}
    app="$WORK/flatpak/app"
    repo="$WORK/flatpak/repo"
    install_tree "$app/files"
    # Inside the sandbox the layouts our app ships as examples live under /app.
    install -d "$app/files/share/choab-terminal"
    install -m 644 "$STAGE/LICENSE" "$app/files/share/choab-terminal/LICENSE"
    install -m 644 "$STAGE/README.md" "$app/files/share/choab-terminal/README.md"

    cat > "$app/metadata" <<META
[Application]
name=$APP_ID
runtime=org.gnome.Platform/$flatpak_arch/$runtime_branch
META

    # Model the terminal's needs after GNOME Console: a terminal is expected to
    # reach the host filesystem, and it spawns shells through the Flatpak portal
    # so `choab` started from a pane stays a host command.
    flatpak build-finish "$app" \
        --command=choab-terminal \
        --share=network --share=ipc \
        --socket=wayland --socket=fallback-x11 \
        --device=dri \
        --filesystem=host \
        --talk-name=org.freedesktop.Flatpak \
        --talk-name=org.freedesktop.portal.Desktop \
        --talk-name=org.freedesktop.portal.Documents \
        >/dev/null

    mkdir -p "$repo"
    flatpak build-export --arch="$flatpak_arch" --subject="Choab Terminal $VERSION" \
        "$repo" "$app" stable >/dev/null

    out="$DIST/$APP_ID-$VERSION-$flatpak_arch.flatpak"
    rm -f "$out"
    flatpak build-bundle --arch="$flatpak_arch" "$repo" "$out" "$APP_ID" stable >/dev/null
    echo "==> flatpak: $out"
}

formats=${*:-all}
[ "$formats" = all ] && formats="deb rpm flatpak"
for format in $formats; do
    case $format in
        deb)     build_deb ;;
        rpm)     build_rpm ;;
        flatpak) build_flatpak ;;
        *)       echo "usage: $0 [deb|rpm|flatpak|all]..." >&2; exit 2 ;;
    esac
done

if [ -d "$DIST" ]; then
    (
        cd "$DIST"
        : > SHA256SUMS
        for f in "$NAME.tar.gz" choab-terminal_*_*.deb choab-terminal-*-[0-9]*.rpm "$APP_ID"-*-*.flatpak; do
            if [ -f "$f" ]; then sha256sum "$f" >> SHA256SUMS; fi
        done
        sort -k2 -o SHA256SUMS SHA256SUMS
    )
    echo "==> sums:    $DIST/SHA256SUMS"
fi
