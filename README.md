# Choab Terminal

A native cross-platform terminal emulator with a folder browser, custom tab and
header styles, draggable split panes, live running layouts, a visual layout
builder, a built-in theme editor, and CLI subagent relay — written in **Rust**
(`gtk4-rs` + `libadwaita` + `alacritty_terminal`), no webview, no tmux.

---

## Features

- **Customisable Window & Tabs**
  - **4 Tab Styles**: *Chrome* (attached top-rounded tabs merging into the terminal), *Underline* (flat tabs with a 2.5px bottom accent bar), *Pill* (floating rounded pills), and *Segmented* (macOS-style capsule track).
  - **4 Header Styles**: *Tinted*, *Flat*, *Accent*, and *Glass*.
  - **Per-Pane Caption Bars & Framed Cards**: Optional pane headers displaying live status dots, terminal ID badges (`#t1`, `#queen`), working directory, status badges, and one-click *Split Right*, *Split Down*, *Edit ID/Theme*, and *Close* buttons, with configurable card spacing (`0–12px`) and unfocused pane dimming.
  - **Interactive Status Bar**: Bottom bar with active layout, tab/pane counter, clickable `#id` badge, clickable working directory, a **Quick Appearance & Theme Switcher** popover, and zoom level.
- **Sidebar: Folder Browser & Live Running Layouts**
  - **Files**: Pill breadcrumb navigation, instant folder filter search, one-click *"New terminal in current folder"* banner, and folder row actions.
  - **Running Layouts**: Multiple layout sessions stay alive simultaneously in the sidebar. Switching layouts swaps the tab strip and visible terminals while background processes continue running.
  - **Saved Layout Files & Workspaces**: Auto-discovers `~/.config/choab-terminal/layouts/*.json` and saved workspaces in the sidebar for one-click launch or visual editing.
- **Visual & Raw JSON Layout Builder**
  - Two-way synchronized **Visual Builder** (tab list, recursive split editors with draggable ratio handles, pane cards with folder chooser, command mode, terminal ID, per-terminal theme override, and snippets) and **Raw JSON** editor with live schema validation.
  - Commands can be **run**, **typed at the prompt without pressing Enter**, **skipped**, or **asked on open**.
- **31 Built-in Themes + Live Theme Editor**
  - Dracula, Nord ×2, Gruvbox ×2, Solarized ×2, One Dark, Monokai, Tokyo Night ×2, Catppuccin ×4, Kanagawa, Everforest ×2, Rosé Pine ×3, GitHub ×3, One Light, PaperColor, Ayu ×2, Flexoki ×2, plus *Follow desktop*.
  - Built-in **Theme Editor** in Preferences with colour pickers for background, foreground, accent, cursor, all 16 ANSI colours, and chrome overrides, saved to `~/.config/choab-terminal/themes.json` and hot-reloaded live.
- **CLI Subagent Relay**
  - Drive panes and coordinate visible CLI subagents directly from any shell:
    - `choab-terminal pane --id api --cwd ~/proj --cmd claude --title "T1 · working"`
    - `choab-terminal send api "run the test suite"`
    - `choab-terminal read api --tail 50`
    - `choab-terminal title api "T1 · done"`

---

## Build & Run

```sh
sh scripts/rust-dev.sh build     # compile target/debug/choab-terminal
sh scripts/rust-dev.sh run       # compile and launch Choab Terminal
sh scripts/rust-dev.sh test      # run the choab-core test suite
```

`scripts/rust-dev.sh` automatically sets up pkg-config shims in
`~/.local/grove-dev` against the system GTK4 / libadwaita runtime libraries so
no `-devel` packages are required.

To build a portable release tarball in `dist/`:

```sh
sh packaging/build-dist.sh
```

---

## Project Structure

```
choab-terminal/
├── Cargo.toml                  workspace root
├── crates/
│   ├── core/                   choab-core: config, 31 themes, user themes, layouts (no GTK)
│   └── choab-terminal/         choab-terminal: GTK4 + libadwaita + alacritty_terminal UI
│       ├── src/
│       │   ├── main.rs         CLI entry, session restore, themes.json file watcher
│       │   ├── window.rs       multi-layout window, sidebar paned, status bar, shortcuts
│       │   ├── browser.rs      folder browser + running/saved layouts & workspaces sidebar
│       │   ├── tabstrip.rs     custom tab strip (chrome / underline / pill / segmented)
│       │   ├── panes.rs        recursive split-pane tree builder and serializer
│       │   ├── terminal.rs     PTY + VT emulation + Pango renderer + selection & menu
│       │   ├── prefs.rs        preferences dialog + live theme editor
│       │   ├── editor.rs       visual layout builder + raw JSON editor
│       │   ├── style.rs        dynamic per-theme CSS generator
│       │   └── paths.rs        runtime mirror paths for `choab-terminal read`
│       └── style.css           application chrome stylesheet
├── examples/layouts/           sample layout JSON files
├── docs/                       CLI automation and subagent relay design docs
├── scripts/rust-dev.sh         zero-devel build/run/test helper
└── packaging/build-dist.sh     portable release packager
```
