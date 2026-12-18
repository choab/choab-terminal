# Choab Terminal

A native cross-platform terminal emulator with a folder browser, custom tab and
header styles, a **`[Main] | [Scrollable Sub-Agents Panel]`** workspace layout,
synchronized subagent workflow scrollback, live running layouts, a visual layout
builder, and a built-in theme editor — written in **Rust** (`gtk4-rs` +
`libadwaita` + `alacritty_terminal`), no webview, no tmux.

---

## Features

- **`[Main] | [Scrollable Sub-Agents Panel]` Architecture**
  - **Left Panel (`Main` / Principal Coordinator)**: The primary coordinator terminal (`👑 main`) occupies the full height on the left side of a draggable horizontal `Gtk.Paned`. When no sub-agents exist yet, `main` fills 100% of the tab width.
  - **Right Panel (`Scrollable Sub-Agents Panel`)**: As soon as 1 to 30+ sub-agents are spawned (`choab-terminal pane`, `choab_pane`, `choab_send`, or **＋ Sub-Agent**), they appear as full-width stacked terminal cards inside a vertical `Gtk.ScrolledWindow` on the right—never crushed into narrow slivers.
  - **Sub-Agents Header & Card Controls**: Includes quick-jump chips (`#api`, `#rustDev`, `#tests`, …), a **`↕ Size`** density toggle (*Compact 210px*, *Normal 280px*, *Tall 440px*), per-card **Collapse / Expand (`▾` / `▸`)**, **Promote to Main (`⏮`)**, **Edit ID / Theme (`✎`)**, and **Close (`×`)**.
- **Manual & Synchronized Subagent Scrollback**
  - **Manual Terminal Scrolling**: Every terminal (`main` and each sub-agent) has its own interactive vertical `Gtk.Scrollbar`, right-edge minimap drag scrubbing, smooth touchpad/wheel scrolling (with alternate-screen forwarding for TUI apps like `pi`, `less`, `vim`, `htop`), and `Shift+Up/Down/PageUp/PageDown` keyboard scrollback.
  - **Synchronized Workflow Scrollback (`🔗 Sync Scroll`)**: When enabled, scrolling `main` (or any sub-agent) back to an earlier request or `RESULT` automatically scrolls all sibling sub-agent panes to the matching workflow checkpoint or timestamp.
  - **Workflow Timeline Bar & In-Terminal Chapter Banners**: Lines starting with `[STEP <id>]`, `TASK`, `REQ`, `QUESTION`, or `RESULT` (or stamped via `choab-terminal mark`) are highlighted with tinted chapter bands, left accent bars, right-edge minimap ticks, and clickable timeline pills (`● T1`, `✔ T2`, `⚑ T3`, `▶ Live`).
- **Customisable Window & Tabs**
  - **4 Tab Styles**: *Chrome*, *Underline*, *Pill*, and *Segmented*.
  - **4 Header Styles**: *Tinted*, *Flat*, *Accent*, and *Glass*.
  - **Interactive Status Bar**: Bottom bar with active layout, tab/pane counter, clickable `#id` badge, clickable working directory, a **Quick Appearance & Theme Switcher** popover, and zoom level.
- **Sidebar: Folder Browser, Live & Previous Layouts**
  - **Files**: Pill breadcrumb navigation, instant folder filter search, and one-click *"New terminal in current folder"* banner.
  - **Running & Previous Layouts**: Multiple layout sessions stay alive simultaneously in **RUNNING LAYOUTS**. Any closed or previously opened layout is remembered in **PREVIOUS LAYOUTS** (`config.json`) for one-click reopening, alongside **SAVED LAYOUT FILES** (`~/.config/choab-terminal/layouts/*.json`) and **SAVED WORKSPACES**.
- **8 Curated Light & Dark Themes + System + Live Theme Editor**
  - Four deep dark themes paired with their four opposite light counterparts, each with hand-tuned header, sidebar, border and accent tones.
  - Built-in **Theme Editor** in Preferences with colour pickers for background, foreground, accent, cursor, all 16 ANSI colours, and chrome overrides, saved to `~/.config/choab-terminal/themes.json` and hot-reloaded live.
- **CLI Subagent Relay & Pi Extension**
  - Drive panes and coordinate visible CLI subagents from any shell, or from Pi through the bundled extension (`extensions/choab-subagents.ts`, installed with `pi install git:github.com/choab/choab-terminal`):
    - `choab-terminal list`
    - `choab-terminal pane --id api --cwd ~/proj --cmd bash --title "T1 · working"`
    - `choab-terminal send api "cargo test" --step T1`
    - `choab-terminal read api --tail 60`
    - `choab-terminal title api "T1 · done"`
    - `choab-terminal mark T1 "Refactor auth" --state task`
    - `choab-terminal jump T1` / `choab-terminal jump live`
    - `choab-terminal --demo-workflow`

---

## Install (prebuilt, no compiler)

Every release is built in CI on Ubuntu 24.04 and ships four files:

| File | Install with |
|---|---|
| `choab-terminal_<ver>_amd64.deb` | `sudo apt install ./choab-terminal_*.deb` |
| `choab-terminal-<ver>-1.<arch>.rpm` | `sudo dnf install ./choab-terminal-*.rpm` |
| `io.github.choab.ChoabTerminal-<ver>-x86_64.flatpak` | `flatpak install ./io.github.choab.ChoabTerminal-*.flatpak` |
| `choab-terminal-<ver>.tar.gz` | `tar -xzf … && cd choab-terminal-*/ && ./install.sh` |

The tarball is the no-root option: `install.sh` puts the binary in
`~/.local/bin` (plus the `choab` and `grove` aliases), and installs the desktop
entry, icon and AppStream metadata under the same prefix (`PREFIX=… ./install.sh`
to move it). `./uninstall.sh` reverses it.

Runtime requirements are just GTK 4.12+ and libadwaita 1.5+ — already present
on Ubuntu 24.04, Fedora 40+, Debian trixie and Arch. The Flatpak bundle brings
its own `org.gnome.Platform` runtime instead. Releases live at
[github.com/choab/choab-terminal/releases](https://github.com/choab/choab-terminal/releases).

---

## Build & Run

```sh
sh scripts/rust-dev.sh build     # compile target/debug/choab-terminal & link ~/.local/bin/choab-terminal
sh scripts/rust-dev.sh run       # compile and launch Choab Terminal
sh scripts/rust-dev.sh test      # run the choab-core test suite
```

To build a portable release tarball in `dist/`:

```sh
sh packaging/build-dist.sh           # dist/choab-terminal-<ver>/ + .tar.gz
sh packaging/build-packages.sh all   # from that staged tree: .deb, .rpm, .flatpak
sh packaging/build-packages.sh deb   # or just one format
```

All four artefacts come from the same staged tree, so the binary in the .deb,
the .rpm, the Flatpak bundle and the tarball are byte-identical.

Pushing a `v*` tag (`git tag v0.4.8 && git push origin v0.4.8`) makes
`.github/workflows/release.yml` build that tarball and attach it to a GitHub
Release, after checking the tag matches `VERSION` in `crates/core/src/config.rs`.

---

## Pi extension & skill

This repository is also a [Pi package](https://pi.dev/packages), so the agent
integration is versioned with the terminal it drives:

```sh
pi install git:github.com/choab/choab-terminal@v0.4.8
```

That installs two resources:

- `extensions/choab-subagents.ts` — the tools `choab_panes`, `choab_send`,
  `choab_read`, `choab_pane`, `choab_mark`, `choab_agent`, `choab_inbox`,
  `choab_report` and `choab_models`, plus the Brain sleep/wake inbox watcher.
- `skills/choab-terminal/SKILL.md` — when to use them: spawning a sub-agent under
  a model-appropriate route, verifying it runs, checkpointing a workflow, and
  reporting back to the creator Brain.

The extension needs a running Choab Terminal window. It finds the binary through
`CHOAB_BIN`, then `PATH`, then the usual install prefixes (`~/.local/bin`,
`/usr/local/bin`, `/usr/bin`); set `CHOAB_TREE` if you only have a checkout with
`target/release/choab-terminal`.

Working on the extension itself? Point Pi at the checkout instead of installing a
second copy:

```sh
ln -sf "$PWD/extensions/choab-subagents.ts" ~/.pi/agent/extensions/choab-subagents.ts
ln -sfn "$PWD/skills/choab-terminal" ~/.agents/skills/choab-terminal
```

Do not do both — Pi would load the extension twice and the tool names would collide.
`npm ci && npx tsc --noEmit && node scripts/check-pi-package.mjs` is what CI runs.

---

## Project Structure

```
choab-terminal/
├── Cargo.toml                  workspace root
├── AGENTS.md                   subagent CLI & workflow reference for coding agents
├── crates/
│   ├── core/                   choab-core: config, 8 curated themes, user themes, layouts (no GTK)
│   └── choab-terminal/         choab-terminal: GTK4 + libadwaita + alacritty_terminal UI
│       ├── src/
│       │   ├── main.rs         CLI entry, session restore, themes.json file watcher
│       │   ├── window.rs       multi-layout window, workflow timeline bar, status bar
│       │   ├── browser.rs      folder browser + running/previous/saved layouts sidebar
│       │   ├── tabstrip.rs     [Main] | [Scrollable Sub-Agents Panel] tab container & strip
│       │   ├── panes.rs        terminal spawner and layout tree serializer
│       │   ├── terminal.rs     PTY + VT emulation + Pango renderer + scrollbar & minimap
│       │   ├── prefs.rs        preferences dialog + live theme editor
│       │   ├── editor.rs       visual layout builder + raw JSON editor
│       │   ├── style.rs        dynamic per-theme CSS generator
│       │   ├── icons.rs        compiled-in choab-*-symbolic icon set (assets/icons/)
│       │   └── paths.rs        runtime mirror paths for `choab-terminal read`
│       └── style.css           application chrome stylesheet
├── extensions/                 Pi extension: the choab_* agent tools (TypeScript)
├── skills/choab-terminal/      Pi skill: when and how to drive those tools
├── package.json                makes this repo a Pi package (`pi install git:…`)
├── examples/layouts/           sample layout JSON files
├── docs/                       CLI automation and subagent relay design docs
├── scripts/rust-dev.sh         zero-devel build/run/test helper
├── packaging/build-dist.sh     staged release tree + portable tarball
├── packaging/build-packages.sh .deb / .rpm / Flatpak bundle from that tree
├── packaging/{deb,rpm,flatpak,metainfo}/  per-format metadata & maintainer scripts
└── .github/workflows/          ci.yml (tests, typecheck) + release.yml (tarball, .deb, .rpm, Flatpak)
```

---

## License

MIT — see [LICENSE](LICENSE).

---

## Family

CHOAB is a small set of native Linux tools: **choab-terminal** (terminals and
sub-agents) · **choab-zip** (archives) · **choab-player** (media) ·
**choab-press** (documents & printing).
