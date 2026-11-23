# Choab Terminal — Agent & Subagent Instructions

When working inside or driving **Choab Terminal** (`choab-terminal` / `choab`), every tab is organized into a two-zone workspace:

```text
[ Main / Principal (left) ] | [ Scrollable Sub-Agents Panel (right: sub-agent 1 .. sub-agent 30+) ]
```

- **`main`** is the principal coordinator pane on the left. Never target `main` when delegating subagent tasks (only `choab_report` posts completion notices to `main`).
- All spawned sub-agents (`api`, `web`, `tests`, `rustDev`, `rustChecker`, …) live in the vertically scrollable Sub-Agents Panel on the right, each with full terminal width, its own scrollbar/minimap, collapse/expand controls, and synchronized workflow scrollback.

## Pi Extension Tools (`~/.pi/agent/extensions/choab-subagents.ts`)

| Tool | Purpose |
|---|---|
| `choab_panes` | List all live panes (`id`, `caption`, `ready`/`busy?`, last painted line) |
| `choab_send` | Send text + Enter to a subagent pane (with optional `step`, `state`, `title`) |
| `choab_read` | Read the last $N$ lines from a subagent pane's scrollback mirror |
| `choab_pane` | Spawn a new visible subagent pane (`id`, `cwd`, `cmd`, `title`) into the scrollable sub-agents panel |
| `choab_mark` | Stamp a synchronized workflow checkpoint across panes, or `jumpOnly=true` to scroll all panes in unison |
| `choab_agent` | Launch a model-bound Pi subagent (`deepseek`, `muse`, or `argon`) in a pane and send its task prompt |
| `choab_report` | Subagent completion tool: writes atomic JSON report, updates pane caption, and notifies `main` |
| `choab_inbox` | Principal/Main mailbox: `action="watch"` delivers subagent reports as user messages when `main` settles |

## Quick Subagent CLI Reference (`choab-terminal` or `choab`)

```sh
# List all active panes, their IDs, busy/idle state, status captions, CWDs, and workflow steps
choab-terminal list

# Spawn a new visible subagent pane into the scrollable sub-agents panel (idempotent if ID exists)
choab-terminal pane api --cwd . --title "T1 · ready"

# Send a command or prompt to a subagent pane (auto-spawns the pane if ID doesn't exist yet!)
# Also stamps a synchronized scrollback checkpoint (--step T1) across all panes in the tab
choab-terminal send api "cargo check" --step T1

# Update a subagent pane's caption badge & status dot (working=cyan, question=amber, done=green)
choab-terminal title api "T1 · working"
choab-terminal title api "T1 · done"

# Read a subagent pane's recent terminal output
choab-terminal read api --tail 80

# Stamp a synchronized workflow checkpoint across all panes in the active tab
choab-terminal mark T1 "TASK: Refactor auth module" --state task
choab-terminal mark T2 "RESULT: All tests passing" --state done

# Scroll all panes in the tab simultaneously to checkpoint T1 (or back to 'live')
choab-terminal jump T1
choab-terminal jump live
```

## Subagent Output Milestone Prefixes

Any line printed in a subagent terminal starting with one of these prefixes is automatically indexed into the **WORKFLOW** timeline bar, highlighted with a chapter divider band, and plotted on the right-edge minimap track:

- `[STEP T1] TASK: ...`
- `TASK T1 ...` / `REQ T1 ...` (Purple task milestone)
- `QUESTION T1 ...` / `⚑ ...` (Amber question / approval gate)
- `RESULT T1 ...` / `✔ ...` (Green resolved milestone)
