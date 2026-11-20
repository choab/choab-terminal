# Grove

A terminal in the spirit of GNOME Console, with the things I kept missing:
a **folder browser in the sidebar** for jumping into a project with one click,
**panes** inside tabs, **saved workspaces** (tabs + panes + folders + commands),
**session restore**, and a preferences dialog where everything is configurable.

Native GTK 4 + libadwaita + VTE — no Electron, no tmux, no extra packages.

```sh
grove                    # open a window (or raise the running one)
grove ~/src/myproj       # open a terminal in that folder
grove --workspace dev    # open a saved workspace
```

## Layout

```
┌──────────────────────────────────────────────────────────────┐
│ ☰  ▭ ▦  ⌨  ⋮ │ tab tab tab + ┃ ⊕ ⋮               │
├────────────────────┬─────────────────────────────────────────┤
│ home ‹ aub         │                                         │
│  📁 android-sdk  ⤷ │            terminal pane 1               │
│  📁 Applications ⤷ │                                         │
│  📁 bin          ⤷ │─────────────────────────────────────────│
│  📁 Documents    ⤷ │      pane 2      │      pane 3          │
└────────────────────┴─────────────────────────────────────────┘
```

- **Files page** — folders only (fast, no noise). Click a row to walk into it,
  press the **⤷ button** on a row (or the ⤷ button in the sidebar header, or
  right-click → *New Terminal Here*) to start a shell in that folder.
  Breadcrumbs, parent folder, home and "show hidden" are in the path bar and
  the ⋮ menu.
- **Layouts page** — every **running layout** in this window: name, tab and
  terminal counts, a `×` to close it. Clicking one shows its terminals in the
  viewport and **hides the others without stopping them** — their shells keep
  running in the background, exactly like tabs in a browser window. `＋` creates
  an empty layout, *Open Layout…* loads a layout file into the list.

## Tabs

The tab strip is drawn by Grove itself, not by `Adw.TabBar`, so it looks and
behaves like a browser's: tabs touch each other, rounded on top only, the
selected tab is painted in the terminal's background colour so it reads as part
of the page, the close button appears on hover (or on the selected tab), middle
click closes, and everything scrolls sideways when the strip fills up. The
header is 26 px tall, tabs are 24 px.

## Sidebar width

Default is **173 px** — two thirds of the 260 px the first build used, not a
fraction of the window. It is a plain pixel width, so it does not get wider when
you maximise the window, and you can change it three ways:

- **drag the divider** — the sidebar and the terminals live in a `Gtk.Paned`,
  so the handle is draggable with the mouse and the width is remembered as pixels
- the sidebar `⋮` menu: *1/3 of the window*, *2/3 of the window*, *narrow (173 px)*
- Preferences → Layout → Sidebar width

## Panes

Typing `exit` (or any shell dying) closes that pane; when it was the last pane
the tab closes, and when it was the last tab the window closes — the same
behaviour a terminal is expected to have. Preferences → Shell → *Close the pane
when its shell exits* turns it off if you want to keep reading a dead pane.

`Ctrl+Shift+D` splits right, `Ctrl+Shift+E` splits below, `Ctrl+Shift+W` closes
the focused pane (and the tab when it was the last one). Panes nest — split a
pane that is already part of a split. `Ctrl+Alt+Right/Left` moves between panes.

## Running layouts (the sidebar list)

A window can hold several layouts at once. Load `agents.json`, `java-api.json`,
`vue-ui.json` and the *Layouts* page lists them; clicking `vue-ui` shows its tabs
and terminals while the Java build and the agent CLIs keep running out of sight
(their processes are untouched — only the widget is hidden). A red dot marks a
layout whose shell rang the bell while you were elsewhere.

Loading a file always *adds* a running layout (`Open Layout File…` → Run / Type /
Ignore / Edit, or "Open in New Window"); closing a layout (row `×`,
`Ctrl+Shift+Q`) ends its shells. The whole set — names, file paths, tabs, panes,
folders and commands — is saved with the session, so a restart brings every
running layout back on the same list.

## Workspaces = terminals + folders + commands

A workspace is a list of tabs; each tab is a tree of panes; each pane stores a
folder and, optionally, a command that runs when the pane opens. When the
command finishes you are left at a shell in that folder (turn it off in
Preferences → Shell → *Keep the pane after a command ends*).

Everything is plain JSON in `~/.config/grove/config.json`:

```json
"workspaces": {
  "dev-web": {"tabs": [
    {"type": "split", "orientation": "h", "ratio": 0.6,
     "a": {"type": "term", "cwd": "/home/me/web", "command": "npm run dev"},
     "b": {"type": "term", "cwd": "/home/me/web", "command": ""}}
  ], "created": "2026-11-20 00:20"}
}
```

## Layout files (JSON you can keep, edit and share)

A layout is a stand-alone JSON file: tabs, the pane tree inside each tab, a
folder per terminal, a written command per terminal, and what to do with those
commands when the layout is loaded.

```json
{
  "format": "grove-layout",
  "version": 1,
  "name": "dev-web",
  "commands": "ask",
  "window": {"width": 1150, "height": 740, "sidebar": 240},
  "tabs": [
    {"title": "server",
     "layout": {"type": "split", "orientation": "h", "ratio": 0.6,
                "a": {"type": "terminal", "cwd": "~/web",
                      "command": "npm run dev", "mode": "type"},
                "b": {"type": "terminal", "cwd": "~/web",
                      "command": "journalctl -f"}}}
  ]
}
```

- `commands` / per-terminal `mode` is one of `ask`, `run`, `type`, `skip`:
  `run` executes the command, `type` writes it at the prompt **without pressing
  Enter** (you can look at it and decide), `skip` opens a plain shell.
- `tabs[].title` pins the tab label (a shell title change does not overwrite it).
- `window` is optional: width, height and the sidebar width in pixels.
- `~` and `$VARS` are expanded in `cwd`; a missing folder falls back to `$HOME`.
- Files live in `~/.config/grove/layouts/` by default (any path works).

Loading a file never runs anything by surprise: the layout joins the sidebar with
its terminals opened as **plain shells in the right folders**, and the commands
stay *waiting*. The first time you click that layout, a dialog lists them and
asks what to do:

```
Commands in "java-api"
  1. echo building-java; ls /tmp | head -3   (run it)
  2. echo tests-right-here                   (type it)
  3. date                                    (run it)
[As Written] [Run All] [Type All] [Just Shells] [Later]
```

*As Written* respects each command's own `mode` (the `(run it)` / `(type it)`
hint), *Run All* / *Type All* override it, *Just Shells* drops the commands, and
*Later* keeps them waiting so the dialog comes back the next time you click the
layout. The sidebar row shows `3 commands waiting` until you decide.

Loading, saving and editing:

| | |
| --- | --- |
| Main menu → *Open Layout File…* / sidebar *Open Layout…* | adds the file to the running layouts (or a new window, or open it in the editor); commands are asked about when the layout is clicked |
| Main menu → *Save Layout to File…* | writes the tabs you have right now |
| Main menu → *Edit This Layout…* | opens the editor on the current tabs |
| `grove --layout FILE [--mode run\|type\|skip]` | load straight from the command line (`file.json` alone also works) |
| `grove --layout FILE --edit` | open the editor instead of applying |

The editor is a real window with two views of the same document — **Visual**
(the default) and **JSON** — switched from the header:

- **Visual**: a tab list on the left (add / remove / rename), and the pane tree
  of the selected tab on the right. Each pane is a card: *title*, *mode*
  (Run / Type only / Skip), `↔` split side by side, `↕` split top/bottom, `✕`
  remove, **Folder** with a native folder chooser, and a **command** field with a
  **snippets** menu (insert a saved command) and `＋` (save the current command
  as a snippet). Splits show their ratio and can be flipped or merged back.
  Dragging a divider in the visual tree updates the `ratio` in the document.
- **JSON**: the same document as text, with **Format** and **Help** (schema).
  Switching views syncs both ways — JSON is the source of truth, so hand edits
  show up in the visual view and vice versa.
- Invalid JSON or a broken tree is reported in a banner with the offending path
  (e.g. `tabs[0].layout.b is missing (a split needs both ends)` or
  `unknown key 'cmnd' in tabs[0].layout.b`) and nothing is applied until it is
  valid. Unknown keys are rejected on purpose: a typo silently ignored in a file
  you keep is worse than an error.

Snippets live in `config.json` → `snippets`: `[{"name": "syslog", "command":
"tail -f /var/log/syslog"}]`; they are shared by every layout and can be added
right from a pane card.

## Settings (`config.json` → `settings`)

| key | default | meaning |
| --- | --- | --- |
| `theme` | `dracula` | theme id from `themes.py` (21 themes) or `system` |
| `font` | `Adwaita Mono 11` | font + size |
| `font-scale` | `1.0` | zoom (Ctrl±, Ctrl+0) |
| `opacity` | `1.0` | whole-window opacity (0.5 – 1.0) |
| `padding` | `10` | px around the text |
| `cursor-shape` | `block` | `block`, `ibeam`, `underline` |
| `cursor-blink` | `true` | |
| `bell` | `visual` | flash the pane, or `none` |
| `shell` | `""` | empty → `$SHELL` |
| `start-dir` | `~` | where new terminals start |
| `scrollback` | `20000` | lines per terminal |
| `keep-open` | `true` | drop to a shell after a saved command |
| `close-on-exit` | `true` | typing `exit` closes the pane, tab, then window |
| `confirm-close` | `false` | ask before closing a busy tab |
| `show-sidebar` | `true` | |
| `sidebar-width` | `173` | px; drag the divider or use the presets |
| `schema` | `3` | settings-version marker for one-off migrations |
| `sidebar-page` | `files` | `files` or `layouts` |
| `show-hidden` | `false` | dotfolders in the browser |
| `restore-session` | `true` | reopen last session's tabs and panes |

The preferences dialog (`Ctrl+,`) writes exactly these keys, so both routes are
equivalent. `config.json` is saved atomically; a corrupt file is set aside as
`config.json.broken` instead of being lost.

## Keyboard

| | |
| --- | --- |
| New tab / window | `Ctrl+Shift+T` / `Ctrl+Shift+N` |
| Close pane (or tab) | `Ctrl+Shift+W` |
| Split right / down | `Ctrl+Shift+D` / `Ctrl+Shift+E` |
| Next / previous pane | `Ctrl+Alt+Right` / `Ctrl+Alt+Left` |
| Next / previous tab | `Ctrl+Page Down` / `Ctrl+Page Up` |
| Next / previous running layout | `Ctrl+Alt+Page Down` / `Ctrl+Alt+Page Up` |
| New layout / close layout | `Ctrl+Shift+L` / `Ctrl+Shift+Q` |
| Copy / paste | `Ctrl+Shift+C` / `Ctrl+Shift+V` |
| Zoom in / out / reset | `Ctrl++` / `Ctrl+-` / `Ctrl+0` |
| Sidebar | `F9`, focus browser `Ctrl+Shift+F`, up `Alt+Up`, home `Alt+Home` |
| Save layout as workspace | `Ctrl+Shift+S` |
| Preferences / shortcuts | `Ctrl+,` / `Ctrl+?` |
| Quit | `Ctrl+Q` |

## Files

| path | what |
| --- | --- |
| `~/.local/bin/grove` | launcher (`python3 -m grove`) |
| `~/.local/lib/grove-terminal/grove/` | the app: `app.py` window bootstrap, `window.py` UI + actions, `panes.py` split tree, `terminal.py` VTE, `browser.py` sidebar, `prefs.py`, `config.py`, `style.css` |
| `~/.local/share/applications/io.github.aub.Grove.desktop` | launcher entry (KRunner, app menu, "open with" for folders) |
| `~/.config/grove/config.json` | settings, workspaces, last session |

## Notes and limits

- Wayland does not let an application move or tile its own windows, so "easy
  positioning" is solved *inside* the window (panes in a tree) rather than by
  placing windows on screen — your compositor still owns window placement.
- The tab strip is custom, so there is no tab drag-and-drop yet: order is the
  order you opened tabs in. Close buttons, middle click and `Ctrl+PageUp/Down`
  all work.
- Splits are a binary tree, so any pane can be split again; ratios are kept.
- Closing a busy tab asks first only if `confirm-close` is on.
- Pane teardown never runs inside VTE's own `child-exited` signal (closing or
  reparenting a terminal from there is what used to crash on `exit`); the close
  is deferred to the main loop and the pty is closed exactly once.
