# Choab Terminal

A terminal emulator with a folder browser, browser-style tabs, draggable panes,
saved workspaces and a theme per window — **one native codebase on Ubuntu,
Windows and macOS**, no webview, no tmux.

Status: **prototype** (Python/GTK, Linux). The Rust rewrite has not started; this
repository currently holds the working reference implementation in
[`python-ref/`](python-ref/) plus the port plan below.

---

## Why this repo exists

The prototype proves the UX and the data model:

- GNOME-Console-like window: sidebar (folder browser + workspaces) and a tab strip
  drawn by us, Chrome-style (adjacent tabs, rounded on top, selected tab takes the
  terminal background, close button on hover, middle-click closes, scrolls).
- Panes: a binary tree of `Gtk.Paned`s — split right/down, nested splits,
  close a pane, focus follows the pane tree, ratios remembered.
- **Running layouts**: every loaded layout file stays in the sidebar as a live
  entry. Clicking one shows its terminals and hides the others *without stopping
  them* — a Java build, a Vue dev server and your agent CLIs can all keep running
  side by side, and the whole set is restored with the session.
- Workspaces = tabs + panes + folders + optional command per pane, saved as JSON
  and reopenable (`grove --workspace dev-web`), plus full session restore.
- **Layout files**: a stand-alone JSON document (tabs, pane tree, folder, written
  command per terminal, window/sidebar size) that can be loaded, saved or edited
  in a built-in editor with two views — a **visual builder** (tab list, pane
  cards, native folder chooser, command field with snippets, draggable ratios)
  and the **raw JSON**, kept in sync. Commands can be **run**, **typed at the prompt
  without pressing Enter**, or ignored — chosen per file, per terminal, or in a
  dialog when loading. `grove --layout dev-web.json --mode type` from a shell.
  The format (`grove-layout` v1) is specified in
  [`python-ref/grove/layouts.py`](python-ref/grove/layouts.py) and is one of the
  first things the Rust port has to reproduce, since it is plain serde structs.
- 21 themes (Dracula, Nord, Gruvbox ×2, Solarized ×2, One Dark, Monokai,
  Tokyo Night, Catppuccin ×2, Kanagawa, Everforest ×2, Rosé Pine ×2, GitHub ×2,
  One Light, PaperColor, plus "Follow desktop"), each one colouring the window
  background, the header, the tab strip, the sidebar and the terminal itself.

The prototype uses **VTE** for terminal emulation, which only exists on
Linux/BSD. That single dependency is why the project is being rewritten in Rust
instead of shipping the Python version on three platforms.

## Target stack (Rust)

| Layer | Crate / library | Job |
|---|---|---|
| Window + widgets | `gtk4`, `libadwaita` (gtk4-rs) | the same Adwaita look; GTK CSS stays GTK CSS, so `python-ref/style.css` carries over |
| Pseudo terminal | `portable-pty` (WezTerm) | ConPTY on Windows, `forkpty` on macOS/Linux |
| VT emulation | `alacritty_terminal` (parser + grid + scrollback + selection) | replaces VTE |
| Rendering | Pango via GTK `Snapshot` | draw the grid, cursor and selection ourselves |
| Config / themes / layouts | `serde` + `serde_json` | identical schema to the prototype |
| OS glue | `gio`, `glib` | actions, menus, shortcuts, XDG paths |

Kept from the prototype unchanged: the JSON config schema
(`~/.config/grove/config.json`), the theme palette table, the pane-tree shape
(`{"type":"split","a":…,"b":…}`), the workspace/session files, and the CSS
design tokens (24 px tabs, 26 px header, hairline borders).

## Layout

```
choab-terminal/
├── README.md            this file
├── docs/
│   └── driving-grove-from-the-shell.md   remote control / keystroke automation
├── python-ref/          working prototype (GTK4 + libadwaita + VTE, Python)
│   ├── grove/           the package
│   │   ├── app.py window.py panes.py tabstrip.py browser.py
│   │   ├── terminal.py prefs.py config.py themes.py
│   │   └── style.css    layout + chrome CSS (carries over to the Rust build)
│   ├── README-grove.md  the prototype's own documentation
│   └── grove-launcher.sh  dev launcher (`sh python-ref/grove-launcher.sh`)
└── (planned)
    ├── Cargo.toml       workspace root
    ├── crates/
    │   ├── core/        config, themes, layouts, workspaces (no GTK)
    │   ├── term/        pty + emulation + the terminal widget
    │   └── ui/          window, tab strip, sidebar, panes, preferences
    └── packaging/       .deb / Flatpak / WiX / .dmg
```

## Roadmap

1. **core** — port `config.py` + `themes.py` to Rust with the same JSON schema and
   the same 21 palettes; unit tests read the existing prototype config files.
2. **ui** — `gtk4-rs` shell: window, sidebar, tab strip, panes, theme CSS,
   preferences. Same look as `python-ref/`, no terminal yet (static placeholder).
3. **term** — `portable-pty` + `alacritty_terminal` + Pango rendering:
   spawn/render/input first, then resize + scrollback + selection, then mouse
   reporting, hyperlinks, OSC 7/2 (cwd/title), IME.
4. **cross-platform** — Windows (ConPTY, GTK runtime bundle in the installer),
   macOS (`gtk-mac-bundler`), `.deb`/Flatpak for Linux.
5. **parity checks** — the same tab/pane/workspace/theme scenarios run against
   both implementations.

## Build a distribution

```sh
packaging/build-dist.sh
```

Produces in `dist/`:

| | |
| --- | --- |
| `grove-terminal-0.1.0/` | portable tree — run `bin/grove`, no install needed |
| `grove-terminal-0.1.0.tar.gz` | the same tree, packed (correct file modes) |
| `grove-terminal-0.1.0-1.fc44.noarch.rpm` | Fedora/RHEL package (installs `/usr/bin/grove`) |
| `SHA256SUMS` | checksums |

Ways to test it:

```sh
dist/grove-terminal-0.1.0/bin/grove                       # run in place
dist/grove-terminal-0.1.0/install.sh                      # install to ~/.local
dist/grove-terminal-0.1.0/bin/grove --layout \
    examples/layouts/dev-web.json                         # bundle with a layout

tar -C /tmp -xzf dist/grove-terminal-0.1.0.tar.gz         # portable copy
/tmp/grove-terminal-0.1.0/bin/grove

sudo dnf install dist/grove-terminal-0.1.0-1.fc44.noarch.rpm   # system package
```

The bundle needs `python3-gobject`, `gtk4`, `libadwaita` and `vte291-gtk4` (the
rpm declares them; the portable tree expects them to be present). Configuration
and layouts stay in `~/.config/grove`, so every build shares the same settings.

Note: staging happens in `/tmp` because a repository on NTFS/FAT (like
`/mnt/DATA`) ignores `chmod`, which would give every file inside the tarball the
same mode.

## Running the prototype

```sh
# Linux, GTK 4 + libadwaita + VTE 3.91 (GTK4 flavour)
sudo dnf install python3-gobject gtk4 libadwaita vte291-gtk4   # Fedora
sudo apt install python3-gi gir1.2-gtk-4.0 gir1.2-adw-1 gir1.2-vte-3.91

cd python-ref
PYTHONPATH=. python3 -m grove            # or: sh grove-launcher.sh
```

The sidebar + terminal area are a single `Gtk.Paned`: the divider is draggable with
the mouse (width remembered in pixels), plus presets for 1/3, 2/3 of the window and
the narrow default. The theme catalogue drives the window background, the header,
the tab strip, the sidebar and the terminal from one palette; the default is
`dracula`, and "Follow desktop" is still available for a system-matching chrome.
