#!/bin/sh
# Build and run Choab Terminal without installing any -devel package.
#
#   scripts/rust-dev.sh build     # compile
#   scripts/rust-dev.sh run       # compile + run
#   scripts/rust-dev.sh test      # core tests
#
# gtk4-rs ships pre-generated bindings and never compiles C headers; it only
# needs pkg-config to *find* the libraries to link against. The GTK4,
# libadwaita and friends runtime libraries are already on a normal desktop, so
# this script fabricates unversioned .so symlinks and .pc files in
# ~/.local/grove-dev and points pkg-config at them. Nothing outside your home
# directory is touched.
#
# If you ever install the real -devel packages, this shim simply becomes unused
# (the system .pc files take precedence only if you drop PKG_CONFIG_PATH).
set -eu

here=$(cd "$(dirname "$0")/.." && pwd)
shim=${GROVE_DEV_PREFIX:-$HOME/.local/grove-dev}
libdir=$shim/lib
pcdir=$shim/pkgconfig

# ---------------------------------------------------------------- the shim
pc() {
    name=$1
    version=$2
    lib=$3
    printf 'Name: %s\nDescription: %s (grove runtime shim)\nVersion: %s\nLibs: -L%s -l%s\n' \
        "$name" "$name" "$version" "$libdir" "$lib" > "$pcdir/$name.pc"
}

# Locate a runtime .so, honouring the Debian/Ubuntu multiarch directory.
find_lib() {
    multiarch=$(gcc -print-multiarch 2>/dev/null || cc -print-multiarch 2>/dev/null || true)
    for dir in "/usr/lib/$multiarch" /usr/lib64 /usr/lib /usr/local/lib; do
        if [ -e "$dir/$1" ]; then
            printf '%s\n' "$dir/$1"
            return 0
        fi
    done
    return 1
}

link() {
    target=$(find_lib "$1" || true)
    if [ -n "$target" ]; then
        ln -sf "$target" "$libdir/$2"
    else
        printf 'rust-dev: missing runtime library %s — Grove needs GTK4 installed\n' "$1" >&2
        exit 1
    fi
}

# Real installed version of a dpkg package ("4.14.5+ds-..." -> "4.14.5").
# The .pc files must advertise the *actual* runtime API level, otherwise the
# gtk-rs crates happily compile calls to symbols the runtime does not have.
version_of() {
    dpkg-query -W -f='${Version}' "$1" 2>/dev/null \
        | sed -n 's/^\([0-9][0-9]*\.[0-9][0-9.]*\).*/\1/p' | head -n1
}

gtk_version=${CHOAB_GTK_VERSION:-$(version_of libgtk-4-1)}
gtk_version=${gtk_version:-4.14.0}
adw_version=${CHOAB_ADW_VERSION:-$(version_of libadwaita-1-0)}
adw_version=${adw_version:-1.5.0}
glib_version=${CHOAB_GLIB_VERSION:-$(version_of libglib2.0-0)}
glib_version=${glib_version:-2.80.0}

setup_shim() {
    mkdir -p "$libdir" "$pcdir"
    link 'libgtk-4.so.1'          libgtk-4.so
    link 'libadwaita-1.so.0'      libadwaita-1.so
    link 'libglib-2.0.so.0'       libglib-2.0.so
    link 'libgobject-2.0.so.0'    libgobject-2.0.so
    link 'libgmodule-2.0.so.0'    libgmodule-2.0.so
    link 'libgio-2.0.so.0'        libgio-2.0.so
    link 'libffi.so.8'            libffi.so
    link 'libpango-1.0.so.0'      libpango-1.0.so
    link 'libpangocairo-1.0.so.0' libpangocairo-1.0.so
    link 'libpangoft2-1.0.so.0'   libpangoft2-1.0.so
    link 'libharfbuzz.so.0'       libharfbuzz.so
    link 'libharfbuzz-gobject.so.0' libharfbuzz-gobject.so
    link 'libcairo.so.2'          libcairo.so
    link 'libcairo-gobject.so.2'  libcairo-gobject.so
    link 'libgdk_pixbuf-2.0.so.0' libgdk_pixbuf-2.0.so
    link 'libgraphene-1.0.so.0'   libgraphene-1.0.so
    link 'libfreetype.so.6'       libfreetype.so
    link 'libfontconfig.so.1'     libfontconfig.so

    pc glib-2.0           "$glib_version" glib-2.0
    pc gobject-2.0        "$glib_version" gobject-2.0
    pc gmodule-2.0        "$glib_version" gmodule-2.0
    pc gmodule-no-export-2.0 "$glib_version" gmodule-2.0
    pc gio-2.0            "$glib_version" gio-2.0
    pc gio-unix-2.0       "$glib_version" gio-2.0
    pc pango              1.56.0  pango-1.0
    pc pangocairo         1.56.0  pangocairo-1.0
    pc pangoft2           1.56.0  pangoft2-1.0
    pc harfbuzz           10.0.0  harfbuzz
    pc harfbuzz-gobject   10.0.0  harfbuzz-gobject
    pc cairo              1.18.0  cairo
    pc cairo-gobject      1.18.0  cairo-gobject
    pc cairo-png          1.18.0  cairo
    pc cairo-ft           1.18.0  cairo
    pc gdk-pixbuf-2.0     2.43.0  gdk_pixbuf-2.0
    pc graphene-1.0       1.10.0  graphene-1.0
    pc graphene-gobject-1.0 1.10.0 graphene-1.0
    pc freetype2          26.0.0  freetype
    pc fontconfig         2.16.0  fontconfig
    pc gtk4               "$gtk_version" gtk-4
    pc libadwaita-1       "$adw_version" adwaita-1
}

setup_shim
export PKG_CONFIG_PATH=$pcdir${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}

# ------------------------------------------------------------------ commands
cmd=${1:-build}
shift 2>/dev/null || true

profile=debug
for arg in "$@"; do
    [ "$arg" = "--release" ] && profile=release
done

link_bins() {
    mkdir -p "$HOME/.local/bin" "$HOME/.local/share/icons/hicolor/scalable/apps" "$HOME/.local/share/applications"
    ln -sf "$here/target/$profile/choab-terminal" "$HOME/.local/bin/choab-terminal"
    ln -sf "$here/target/$profile/choab-terminal" "$HOME/.local/bin/choab"
    ln -sf "$here/target/$profile/choab-terminal" "$HOME/.local/bin/grove"
    cp -f "$here/crates/choab-terminal/assets/choab-terminal.svg" "$HOME/.local/share/icons/hicolor/scalable/apps/choab-terminal.svg"
    cp -f "$here/crates/choab-terminal/assets/choab-terminal.svg" "$HOME/.local/share/icons/hicolor/scalable/apps/io.github.choab.ChoabTerminal.svg"
}

cd "$here"
case $cmd in
    build)  cargo build -p choab-terminal "$@" && link_bins; printf '\nbuilt: %s/target/%s/choab-terminal (linked in ~/.local/bin/choab-terminal)\n' "$here" "$profile" ;;
    run)    cargo build -p choab-terminal "$@" && link_bins && { pkill -x choab-terminal 2>/dev/null || true; sleep 0.1; exec "$here/target/$profile/choab-terminal"; } ;;
    test)   cargo test -p choab-core "$@" ;;
    *)      printf 'usage: %s [build|run|test]\n' "$0" >&2; exit 2 ;;
esac
