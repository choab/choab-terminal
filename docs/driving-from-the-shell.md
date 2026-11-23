# Driving Choab Terminal from the Shell & Coding Agents

How to control a running **Choab Terminal** (`choab-terminal` / `choab`) window
from bash, a script, or a coding agent (such as Pi, Claude Code, or Codex) —
spawning subagent panes into the scrollable Sub-Agents Panel, sending commands
or keystrokes, reading terminal output, and synchronizing scrollback checkpoints.

---

## 1. Two-Zone Tab Layout (`[Main] | [Scrollable Sub-Agents Panel]`)

Every tab in Choab Terminal is structured into two zones divided by a draggable
horizontal `Gtk.Paned`:

```text
┌─────────────────────────────────┬───────────────────────────────────────────────┐
│                                 │  SUB-AGENTS (N)  [#api] [#web] [#tests] [↕]   │
│                                 ├───────────────────────────────────────────────┤
│         👑 main                 │  ┌─────────────────────────────────────────┐  │
│   (Principal Coordinator)       │  │ ● api   ~/project            T1 · done  │  │
│                                 │  │ $ cargo test                            │  │
│   Full height on the left.      │  └─────────────────────────────────────────┘  │
│   Fills 100% width when no      │  ┌─────────────────────────────────────────┐  │
│   sub-agents exist yet.         │  │ ● web   ~/project/web        T2 · work  │  │
│                                 │  │ $ npm run build                         │  │
│                                 │  └─────────────────────────────────────────┘  │
│                                 │  ▼ Vertically scrollable (1 .. 30+ subagents) │
└─────────────────────────────────┴───────────────────────────────────────────────┘
```

- **`main` (Principal Coordinator)**: The first terminal in a tab (`terms[0]`)
  sits in the full-height left slot and defaults its ID to `main`.
- **Sub-Agents (`terms[1..N]`)**: Every additional pane spawned into the tab is
  placed as a full-width card inside the right-hand **Scrollable Sub-Agents
  Panel** (`Gtk.ScrolledWindow`), so even 10–30+ sub-agents remain wide,
  readable, and easy to navigate.

---

## 2. Quick CLI Reference

`scripts/rust-dev.sh` links `choab-terminal` and `choab` into `~/.local/bin/`,
and every terminal spawned inside Choab Terminal automatically prepends the
binary directory to `PATH` and sets `CHOAB_TERMINAL=1` and `CHOAB_PANE_ID=<id>`.

```sh
# List all active panes, their IDs, busy/idle state, status captions, CWDs & workflow steps
choab-terminal list

# Spawn a new visible sub-agent pane into the right-hand scrollable Sub-Agents Panel
choab-terminal pane --id api --cwd ~/project --cmd bash --title "T1 · ready"

# Send a command or prompt to a pane (presses Enter; auto-spawns the pane if missing!)
choab-terminal send api "cargo test" --step T1

# Type text without pressing Enter (for TUI apps or partial line edits)
choab-terminal --type api "npm run dev"

# Send a real Ctrl+C to interrupt a running command in a pane
choab-terminal --type api $'\x03'

# Update a pane's caption badge & status dot (working=cyan, question=amber, done=green)
choab-terminal title api "T1 · working"
choab-terminal title api "T1 · done"

# Read a pane's recent terminal output (strips trailing blank screen rows)
choab-terminal read api --tail 60

# Stamp a synchronized workflow checkpoint across all panes in the active tab
choab-terminal mark T1 "TASK: Refactor auth middleware" --state task

# Scroll all panes in the tab simultaneously to checkpoint T1 (or back to 'live')
choab-terminal jump T1
choab-terminal jump live

# Launch a 4-pane interactive subagent workflow demo (main + api + web + tests)
choab-terminal --demo-workflow
```

---

## 3. Manual & Synchronized Scrollback

1. **Manual Scrolling (Every Terminal)**:
   - **Scrollbar**: Drag the vertical scrollbar on the right edge of any terminal.
   - **Minimap Scrubbing**: Click or drag along the 14px right-edge workflow
     minimap track to jump anywhere in scrollback history.
   - **Mouse Wheel & Touchpad**: Smooth fractional scroll accumulation works on
     both mouse wheels and Wayland touchpads. When a TUI app (`pi`, `less`,
     `vim`, `htop`) is running in alternate-screen mode, wheel events are
     automatically translated into SGR mouse wheel or Up/Down cursor keys.
   - **Keyboard**: `Shift+Up` / `Shift+Down` (3 lines) and
     `Shift+PageUp` / `Shift+PageDown` (full page).
2. **Synchronized Workflow Scrollback (`🔗 Sync Scroll`)**:
   - When **🔗 Sync Scroll** is active in the Workflow Timeline Bar, scrolling
     `main` (or any sub-agent) up to an earlier request or `RESULT` scrolls all
     sibling panes in that tab to the matching workflow checkpoint or timestamp.
   - Clicking any checkpoint pill (`● T1`, `✔ T2`, `⚑ T3`, `▶ Live`) in the
     Workflow Timeline Bar jumps all panes in unison.

---

## 4. Pi Extension Integration (`~/.pi/agent/extensions/choab-subagents.ts`)

The global Pi extension registers first-class tools for Pi sessions:

- `choab_panes` — list all live panes from `$XDG_RUNTIME_DIR/choab-terminal/`
- `choab_send` — send text + Enter (with optional `step`, `state`, `title`)
- `choab_read` — read the last $N$ painted lines from a pane's mirror
- `choab_pane` — spawn a new sub-agent card into the scrollable panel
- `choab_mark` — stamp or jump a workflow checkpoint across all panes
- `choab_agent` — launch a model-bound Pi sub-agent (`deepseek`, `muse`, or `argon`) in a pane and send its task
- `choab_report` — sub-agent completion tool: writes an atomic JSON report to `$XDG_RUNTIME_DIR/choab-terminal/team/reports/`, updates the pane caption, and notifies `main`
- `choab_inbox` — principal (`main`) mailbox watcher (`action="watch"` wakes `main` with a user message whenever a sub-agent finishes)
