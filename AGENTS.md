# Choab Terminal — Agent & Subagent Instructions

When working inside or driving **Choab Terminal** (`choab-terminal` / `choab`), tabs support two workspace modes (toggled via `Ctrl+Shift+B`, the panel/status bar button, Preferences, or `--no-brain` / `--brain`):

1. **Terminals Only (No Brain)** (`--no-brain`, default):
   - Single terminals open 100% clean with zero extra header bars or overlays.
   - Multi-terminal tabs stack terminals in a full-width vertically scrollable panel where each terminal card's bottom border can be dragged to freely extend/shrink its height while the parent container remains scrollable.
2. **Brain + Sub-Agents** (`--brain`):
   ```text
   [ Main / Principal (left) ] | [ Scrollable Sub-Agents Panel (right: sub-agent 1 .. sub-agent 30+) ]
   ```
   - **Tab-contained Brain**: each tab has its own independent Brain (`role: brain` at index `0`) and Sub-Agents panel. Never send subagent tasks to a tab's brain pane; every spawned sub-agent inherits `CHOAB_PANE_ID`, `CHOAB_TAB_ID`, `CHOAB_CREATOR_PANE`, and `CHOAB_BRAIN_PANE`, so discovery, spawning, sending, checkpoints, and `choab_report` always stay strictly inside the creator's **mother tab**.
   - All spawned sub-agents (`api`, `web`, `tests`, `rustDev`, `rustChecker`, …) live in the vertically scrollable Sub-Agents Panel on the right of their mother tab, each with a bottom drag-resize handle, its own scrollbar, collapse/expand controls, and synchronized workflow scrollback.

## Pi Extension Tools (`extensions/choab-subagents.ts`, shipped as the `choab-terminal-pi` package)

| Tool | Purpose |
|---|---|
| `choab_panes` | List panes in your mother tab (`id`, `alias`, `role`, `process`, `cwd`, `caption`, last painted line). Pass `allTabs=true` to inspect other tabs |
| `choab_send` | Send text + Enter (or `enter=false`) to a mother-tab pane, with optional `step`, `state`, `title`, `interrupt=true`, `moveToTab`, or `close=true` |
| `choab_read` | Read the last $N$ lines from a mother-tab pane's scrollback mirror |
| `choab_pane` | Spawn a new visible subagent pane (`id`, `cwd`, `cmd`, `title`, `height`, `model`) inside your mother tab |
| `choab_mark` | Stamp a synchronized workflow checkpoint across your mother tab, or `jumpOnly=true` to scroll its panes in unison |
| `choab_agent` | Launch/reuse a model-bound Pi subagent in your mother tab (auto-routed with Price-vs-Efficacy awareness), pin `CHOAB_CREATOR_PANE`/`CHOAB_BRAIN_PANE`, verify Pi is running, and arm the Brain's live inbox watcher |
| `choab_models` | Inspect scored Pi models (`action="scores"` / `allModels=true`), calibrate scores (`set-score` / `remove-score`), configure task-model routing, manage saved layouts (`layouts`, `layouts-path`, `open-layout`, `close-layout`, `delete-layout`), toggle Brain/No-Brain mode, and access persistent memory |
| `choab_report` | Subagent exit ramp: writes an atomic `0444` JSON report to `$XDG_RUNTIME_DIR/choab-terminal/team/reports/`, updates pane caption, and wakes the creator brain (via live inbox watcher, or PTY fallback) |
| `choab_inbox` | Brain sleep/wake mailbox: `action="sleep"` arms a live `fs.watch` watcher and immediately puts the Brain to sleep (`terminate: true`, 0 polling) until a subagent report wakes it via `pi.sendUserMessage()`; also supports `watch`, `drain`, `list`, `stop` |

## Subagent Lifecycle Rules (create / verify / sleep / reuse / switch / close)

- **Create** a pane only for genuinely parallel work (disjoint worktrees) or a
  long-lived service; cap Pi subagents at 3–4 per mother tab.
- **Optimize models by Price vs. Efficacy**: pick the cheapest model with
  sufficient efficacy (`choab_models action="scores"`), escalating only on
  genuine complexity or two failures on one root cause.
- **Verify running** immediately after creating and prompting a subagent: check
  `choab_agent`'s `Verification:` status (confirming `process=pi` and no startup
  error), or inspect with `choab_panes`/`choab_read` before sleeping.
- **Sleep, never poll**: once all parallel subagents are verified running, call
  `choab_inbox(action="sleep")` so the Brain sleeps with 0 token spend and wakes
  automatically the instant a subagent report arrives.
- **Reuse & switch model in place**: warm panes in the same `cwd` default to
  `mode="prompt"` and switch models via `/model <id>` (<350 ms). Send `/new` to
  reset polluted context.
- **Contact creator brain only**: subagents inherit `CHOAB_CREATOR_PANE` /
  `CHOAB_BRAIN_PANE` / `CHOAB_TAB_ID` and must always report to the brain pane
  that created them in their mother tab — never the active tab's brain.
- **Interrupt** (`interrupt=true`) to stop a hung command; **close** (`close=true`)
  promptly whenever a subagent is no longer needed (task completed and verified
  with no immediate follow-up queued) so the mother tab stays clean.

## Quick Subagent CLI Reference (`choab-terminal` or `choab`)

```sh
# List panes in your mother tab (or --all-tabs for every tab)
choab-terminal list [--all-tabs]

# Switch your mother tab between Terminals Only (No Brain) and Brain + Sub-Agents mode
choab-terminal --no-brain
choab-terminal --brain

# Spawn a new visible pane in your mother tab with custom height and remembered model
choab-terminal pane api --cwd . --title "T1 · ready" --height 360 --model auto

# Inspect Price-vs-Efficacy model catalog, override scores, configure routing & memory
choab-terminal models [--all] [--json]
choab-terminal model ui commandcode/meta/muse-ember
choab-terminal model rule "hotfix" commandcode/z-ai/glm-5.3-flash
choab-terminal model score antigravity/gemini-4-argon 94 0.75 3.75 "hard Rust reasoning"
choab-terminal model resolve auto --task "Polish GTK4 CSS and tabstrip UI"
choab-terminal layouts [list|path|open|close|delete|clear-recent] [NAME]
choab-terminal memory [list|get|set|rm] [key] [value]

# Send, stop, close, or read panes in your mother tab
choab-terminal send api "cargo check" --step T1
choab-terminal stop api
choab-terminal close api
choab-terminal title api "T1 · done"
choab-terminal read api --tail 80

# Synchronized workflow checkpoints within your mother tab
choab-terminal mark T1 "TASK: Refactor auth module" --state task
choab-terminal jump T1
choab-terminal jump live
```

## Subagent Output Milestone Prefixes

Any line printed in a subagent terminal starting with one of these prefixes is automatically indexed into the **WORKFLOW** timeline bar, highlighted with a chapter divider band, and plotted on the right-edge minimap track:

- `[STEP T1] TASK: ...`
- `TASK T1 ...` / `REQ T1 ...` (Purple task milestone)
- `QUESTION T1 ...` / `⚑ ...` (Amber question / approval gate)
- `RESULT T1 ...` / `✔ ...` (Green resolved milestone)
