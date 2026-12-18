//! The app's own symbolic icon set.
//!
//! Stock Adwaita artwork mixes weights and metaphors (a pencil for the layout
//! builder, `emblem-system` for settings, a hamburger for the menu), which is
//! what makes the chrome look assembled instead of designed. These icons are
//! drawn on a 16px grid with one stroke weight and one corner radius, and are
//! recoloured by GTK because every name ends in `-symbolic`.
//!
//! The SVGs are compiled in and materialised into the runtime icon theme, so a
//! single installed binary carries its own icon set (`hicolor` + a flat
//! `scalable/` copy, because GTK resolves icon search paths either way).

use std::path::PathBuf;

/// `(icon name, svg source)` — names must end in `-symbolic` to be recoloured.
pub const ICONS: &[(&str, &str)] = &[
    (
        "choab-sidebar-symbolic",
        include_str!("../assets/icons/choab-sidebar-symbolic.svg"),
    ),
    (
        "choab-terminal-symbolic",
        include_str!("../assets/icons/choab-terminal-symbolic.svg"),
    ),
    (
        "choab-plus-symbolic",
        include_str!("../assets/icons/choab-plus-symbolic.svg"),
    ),
    (
        "choab-split-right-symbolic",
        include_str!("../assets/icons/choab-split-right-symbolic.svg"),
    ),
    (
        "choab-split-down-symbolic",
        include_str!("../assets/icons/choab-split-down-symbolic.svg"),
    ),
    (
        "choab-layouts-symbolic",
        include_str!("../assets/icons/choab-layouts-symbolic.svg"),
    ),
    (
        "choab-settings-symbolic",
        include_str!("../assets/icons/choab-settings-symbolic.svg"),
    ),
    (
        "choab-menu-symbolic",
        include_str!("../assets/icons/choab-menu-symbolic.svg"),
    ),
    (
        "choab-folder-symbolic",
        include_str!("../assets/icons/choab-folder-symbolic.svg"),
    ),
    (
        "choab-files-symbolic",
        include_str!("../assets/icons/choab-files-symbolic.svg"),
    ),
    (
        "choab-search-symbolic",
        include_str!("../assets/icons/choab-search-symbolic.svg"),
    ),
    (
        "choab-close-symbolic",
        include_str!("../assets/icons/choab-close-symbolic.svg"),
    ),
    (
        "choab-brain-symbolic",
        include_str!("../assets/icons/choab-brain-symbolic.svg"),
    ),
];

const INDEX_THEME: &str = "[Icon Theme]\nName=Choab Terminal\nComment=Choab Terminal chrome icons\nDirectories=scalable/actions\n\n[scalable/actions]\nSize=16\nType=Scalable\nContext=Actions\n";

/// Write the icon set into the runtime icon theme and register it on the display.
///
/// Returns the directory that was registered so callers can report it.
pub fn install() -> Option<PathBuf> {
    let root = crate::paths::runtime_dir().join("icons");
    let flat = root.join("scalable").join("actions");
    let themed = root.join("hicolor").join("scalable").join("actions");
    std::fs::create_dir_all(&flat).ok()?;
    std::fs::create_dir_all(&themed).ok()?;

    // `hicolor/index.theme` + a flat `scalable/` keep both GTK search-path
    // conventions happy: theme root, or a directory of size dirs.
    let index = root.join("index.theme");
    if std::fs::read_to_string(&index).ok().as_deref() != Some(INDEX_THEME) {
        std::fs::write(&index, INDEX_THEME).ok()?;
    }
    let hicolor_index = root.join("hicolor").join("index.theme");
    if std::fs::read_to_string(&hicolor_index).ok().as_deref() != Some(INDEX_THEME) {
        std::fs::write(&hicolor_index, INDEX_THEME).ok()?;
    }

    for (name, svg) in ICONS {
        for dir in [&flat, &themed] {
            let path = dir.join(format!("{name}.svg"));
            // Rewrite only when the embedded artwork changed: keeps startup cheap.
            if std::fs::read_to_string(&path).ok().as_deref() != Some(*svg) {
                std::fs::write(&path, svg).ok()?;
            }
        }
    }

    if let Some(display) = gtk4::gdk::Display::default() {
        let theme = gtk4::IconTheme::for_display(&display);
        theme.add_search_path(&root);
        theme.add_search_path(&root.join("hicolor"));
    }
    Some(root)
}
