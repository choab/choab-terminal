# Choab Terminal

A native terminal emulator built for **many sub-agents at once**: one Brain pane
on the left, an endlessly scrollable stack of sub-agent panes on the right, and
a synchronized workflow timeline across all of them. Written in **Rust**
(`gtk4-rs` + `libadwaita` + `alacritty_terminal`) — no webview, no tmux.

![Choab Terminal showing a Brain pane on the left and 24 sub-agent cards in the scrollable panel on the right](docs/screenshots/subagents-24.png)

*One Brain, **24 sub-agents**, one scrollable panel: compact cards, stable pane
IDs, quick-jump chips, status dots and workflow checkpoints.*

---

## Sub-agents, as many as your task needs

Choab Terminal is designed for coordinate-and-delegate workflows where a single
main terminal keeps a whole team of CLI workers in sight.

- **Brain + Scrollable Sub-Agents Panel** — The principal pane stays pinned on
  the left; sub-agents land as full-width cards in a vertically scrollable panel
  on the right. One tab can hold **30+ sub-agents** without squeezing them into
  unusable slivers.
- **Every pane has a stable identity** — address panes by short IDs (`api`,
  `web`, `tests`, `docs`, …) from the CLI, a script or the `＋ Sub-Agent`
  button. Each card has its own status caption, colour dot, model/theme
  override, collapse/expand toggle, height cycle and promote-to-Brain button.
- **Compact or tall, your call** — drag any card's bottom border to resize it,
  or use the density control to show more cards at once (Compact / Normal /
  Tall). The header always shows `SUB-AGENTS (N)` and a horizontal strip of
  quick-jump chips.
- **Workflow checkpoints across the whole team** — mark stages (`T1`, `T2`, …)
  with `choab-terminal mark` or milestone prefixes (`[STEP T1]`, `TASK`,
  `RESULT`, `QUESTION`). The timeline bar and right-edge minimap let you jump
  every sibling pane to the same checkpoint, or back to live output.
- **One terminal or a full split tree** — switch a tab to **Terminals Only**
  (No Brain) mode for a classic 2D split workspace. Tabs and layouts stay alive
  side by side in **Running Layouts**.

```sh
# Spawn panes, drive them and mark the shared workflow timeline
choab-terminal pane api   --cwd ~/proj --title "endpoints"
choab-terminal pane tests --cwd ~/proj --title "suite"
choab-terminal send api "run the endpoint checks" --step T1
choab-terminal mark T2 "all suites green" --state done
choab-terminal jump T2          # scroll every sub-agent to T2
choab-terminal jump live        # bring every sub-agent back to the prompt
```

---

## Curated themes — 8 hand-tuned light & dark pairs

Every built-in theme ships with its own header, sidebar, border and muted
tones, so the chrome, tab strip and terminals belong to the same visual world.
Four deep dark themes are paired with their four opposite light counterparts;
`System` follows the desktop.

![A 2 by 4 grid showing the eight built-in themes with their terminal palettes](docs/screenshots/themes-8.png)

| Dark | Light |
|---|---|
| **Sweet Ambar Blue** *(default)* | **GitHub Light** |
| **Tokyo Night** | **Tokyo Day** |
| **Dracula** | **Catppuccin Latte** |
| **Gruvbox Dark** | **Gruvbox Light** |

- **Live theme editor** — colour pickers for background, foreground, accent,
  cursor, all 16 ANSI colours and chrome overrides, saved to
  `~/.config/choab-terminal/themes.json` and hot-reloaded as you edit.
- **4 tab styles** (*Chrome*, *Underline*, *Pill*, *Segmented*) and **4 header
  styles** (*Tinted*, *Flat*, *Accent*, *Glass*).
- **Custom symbolic icon set** — `choab-*-symbolic` artwork compiled into the
  binary, with one stroke weight and corner radius across the whole chrome.

---

## Preferences built for the essentials

Appearance, terminal text, shell behaviour, workspace layout, agents and
advanced geometry are split into dedicated pages, with the nerdy knobs tucked
away under **Advanced**. One switch owns the “ask before closing running
programs” behaviour for panes, tabs and windows.

![Choab Terminal preferences showing the Theme page, options and theme selector](docs/screenshots/preferences.png)

---

## Install (prebuilt, no compiler)

Every release is built in CI on Ubuntu 24.04 and ships four files from the same
staged tree, so the binary inside every format is byte-identical:

| File | Install with |
|---|---|
| `choab-terminal_<ver>_amd64.deb` | `sudo apt install ./choab-terminal_*.deb` |
| `choab-terminal-<ver>-1.<arch>.rpm` | `sudo dnf install ./choab-terminal-*.rpm` |
| `io.github.choab.ChoabTerminal-<ver>-x86_64.flatpak` | `flatpak install ./io.github.choab.ChoabTerminal-*.flatpak` |
| `choab-terminal-<ver>.tar.gz` | `tar -xzf … && cd choab-terminal-*/ && ./install.sh` |

The tarball is the no-root option: `install.sh` puts the binary in
`~/.local/bin` (plus the `choab` and `grove` aliases), and installs the desktop
entry, icon, AppStream metadata and sample layouts under the same prefix
(`PREFIX=… ./install.sh` to move it). `./uninstall.sh` reverses it.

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

To build release artefacts in `dist/`:

```sh
sh packaging/build-dist.sh           # dist/choab-terminal-<ver>/ + .tar.gz
sh packaging/build-packages.sh all   # from that staged tree: .deb, .rpm, .flatpak
sh packaging/build-packages.sh deb   # or just one format
```

Pushing a `v*` tag (`git tag v0.4.8 && git push origin v0.4.8`) makes
`.github/workflows/release.yml` build the tarball, `.deb`, `.rpm` and Flatpak
bundle and attach them to a GitHub Release, after checking the tag matches
`VERSION` in `crates/core/src/config.rs` and `package.json`.

---

## Features at a glance

- **Workspace**
  - `[Main] | [Scrollable Sub-Agents Panel]` per tab, with draggable split
    handle, quick-jump chips, per-card resizing, collapse/expand, promote and
    close.
  - Terminals Only (No Brain) mode with a 2D split tree in a scrollable,
    height-extendable container.
  - Visual layout builder + raw JSON editor; running layouts stay alive
    concurrently, previous layouts and saved workspaces reopen in one click.
- **Terminal**
  - Native PTY + `alacritty_terminal` VT emulation, truecolor, full selection
    backed by the grid (scrollback-anchored, drag auto-scroll), copy/paste with
    bracketed paste, OSC 52 clipboard.
  - Scrollbars, minimap scrubber, wheel/touchpad scrolling and keyboard
    scrollback (`Shift+Up/Down/PageUp/PageDown`).
  - Per-pane theme override, cursor shape/accent/blink, visual bell, font and
    scale settings.
- **Sidebar**
  - Folder browser with breadcrumb pathbar, filter entry and “New terminal in
    this folder”.
  - Running layouts, previous layouts, saved layout files and saved workspaces.
- **Chrome**
  - 8 curated themes + `System` + live theme editor, 4 tab styles, 4 header
    styles, interactive status bar with quick theme switcher.

---

## CLI & sub-agent relay

Every pane can be driven from any shell — useful for scripts and visible CLI
workers:

```sh
choab-terminal list                        # list panes in the current tab
choab-terminal pane --id api --cwd ~/proj  # add a pane to your tab
choab-terminal send api "cargo test" --step T1
choab-terminal read api --tail 60          # read a pane's recent output
choab-terminal title api "T1 · working"    # status caption + coloured dot
choab-terminal mark T1 "Refactor auth" --state task
choab-terminal stop api                    # send Ctrl+C
choab-terminal close api                   # close pane (or its tab if alone)
choab-terminal jump T1 | live              # scroll all sibling panes in sync
choab-terminal --demo-workflow             # launch a 4-pane demo team
```

Layouts are JSON files (`--layout-help` shows the schema); see
[`examples/layouts`](examples/layouts) for ready-made examples, including
team, web-dev, Java and Vue workspaces.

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

Do not do both — Pi would load the extension twice and the tool names would
collide. `npm ci && npx tsc --noEmit && node scripts/check-pi-package.mjs` is
what CI runs.

---

## Project Structure

```
choab-terminal/
├── Cargo.toml                  workspace root
├── AGENTS.md                   subagent CLI & workflow reference for coding agents
├── crates/
│   ├── core/                   choab-core: config, 8 curated themes, user themes, layouts (no GTK)
│   └── choab-terminal/         choab-terminal: GTK4 + libadwaita + alacritty_terminal UI
│       ├── assets/icons/       choab-*-symbolic SVG set compiled into the binary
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
│       │   ├── icons.rs        compiled-in choab-*-symbolic icon set
│       │   └── paths.rs        runtime mirror paths for `choab-terminal read`
│       └── style.css           application chrome stylesheet
├── extensions/                 Pi extension: the choab_* agent tools (TypeScript)
├── skills/choab-terminal/      Pi skill: when and how to drive those tools
├── package.json                makes this repo a Pi package (`pi install git:…`)
├── examples/layouts/           sample layout JSON files
├── docs/screenshots/           README screenshots (synthetic demo content)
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
