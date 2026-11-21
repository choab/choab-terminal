# Choab Terminal — Agent & Subagent Instructions

When working inside or driving **Choab Terminal** (`choab-terminal` / `choab`), you can spawn and coordinate visible subagent panes with synchronized scrollback checkpoints.

## Quick Subagent CLI Reference (`choab-terminal` or `choab`)

```sh
# List all active panes, their IDs, busy/idle state, status captions, CWDs, and workflow steps
choab-terminal list

# Split a new visible subagent pane into the active tab (idempotent if ID already exists)
choab-terminal pane api --cwd . --title "T1 · ready"
choab-terminal pane tests --split down --title "T1 · ready"

# Send a command or prompt to a subagent pane (auto-spawns the pane if ID doesn't exist yet!)
# Also stamps a synchronized scrollback checkpoint (--step T1) across all panes in the tab
choab-terminal send api "cargo check" --step T1

# Update a subagent pane's caption badge & status dot (working=cyan, question=amber, done=green)
choab-terminal title api "T1 · working"
choab-terminal title api "T1 · done"

# Read a subagent pane's recent terminal output (live buffer)
choab-terminal read api --tail 80

# Stamp a synchronized workflow checkpoint across all panes in the active tab
choab-terminal mark T1 "TASK: Refactor auth module" --state task
choab-terminal mark T2 "RESULT: All tests passing" --state done

# Scroll all subagent panes in the tab simultaneously to checkpoint T1 (or back to 'live')
choab-terminal jump T1
choab-terminal jump live
```

## Subagent Output Milestone Prefixes

Any line printed in a subagent terminal starting with one of these prefixes is automatically indexed into the **WORKFLOW** timeline bar, highlighted with a chapter divider band, and plotted on the right-edge minimap track:

- `[STEP T1] TASK: ...`
- `TASK T1 ...` / `REQ T1 ...` (Purple task milestone)
- `QUESTION T1 ...` / `⚑ ...` (Amber question / approval gate)
- `RESULT T1 ...` / `✔ ...` (Green resolved milestone)
