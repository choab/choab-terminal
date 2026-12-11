---
name: choab-terminal
description: Control Choab Terminal panes, launch model-routed Pi sub-agents inside your mother tab, verify they are running, go to sleep waiting for push reports, and close panes when done. Use when the user says "send this to the api panel", "run it in the tester pane", "spin up a dev", "staff this", "run it in parallel", or whenever work should run in a visible sibling terminal instead of this session.
---

# Choab Terminal

A running Choab Terminal window owns panes with stable ids (`main`, `api`, `web`,
`tests`, `rustDev`, `t1`…). Each tab is **self-contained (mother tab)** and supports
two modes (`Ctrl+Shift+B` or `--brain` / `--no-brain`):

- **Terminals Only** (`--no-brain`, default for plain tabs): clean 2D split tree.
- **Brain + Sub-Agents** (`--brain`, automatically enabled on the mother tab when a
  brain spawns a sub-agent): `[Brain (left)] | [Scrollable Sub-Agents Panel (right)]`.

Every PTY spawned by Choab Terminal inherits `CHOAB_TERMINAL=1`, `CHOAB_PANE_ID`,
`CHOAB_TAB_ID`, and `CHOAB_BIN`. Every sub-agent pane additionally inherits
`CHOAB_CREATOR_PANE` and `CHOAB_BRAIN_PANE` pinned to the exact Brain pane that
created it. The CLI uses GApplication/D-Bus with `SEND_ENVIRONMENT`, so every
command (`list`, `pane`, `send`, `read`, `title`, `stop`, `close`, `move`, `mark`,
`jump`, `--brain`/`--no-brain`) automatically stays inside the caller's **mother tab**
— never leaking into whichever tab happens to be active.

Driving it is one tool call — do not hunt for tmux, `gdbus`, or raw sockets.

---

## Pi Extension Tools (`extensions/choab-subagents.ts` in this package)

| Tool | Purpose |
|---|---|
| `choab_panes` | List panes in your mother tab (`id`, `alias`, `tab`, `role`, `process`, `cwd`, `caption`, last painted line). Pass `allTabs=true` only to inspect other tabs. |
| `choab_send` | Send text + Enter (or `enter=false` to type without Enter) to a pane in your mother tab. Also supports `step`/`state`/`title`, `interrupt=true` (Ctrl+C), `moveToTab`, and `close=true`. |
| `choab_read` | Read the last N painted lines from a mother-tab pane's mirror file. |
| `choab_pane` | Spawn a new pane inside your mother tab (`id`, `cwd`, `cmd`, `title`, `height`, `model`). Disambiguates cross-tab collisions (`api` → `api-2`) while preserving the local alias inside your tab. |
| `choab_mark` | Stamp a synchronized workflow checkpoint across your mother tab, or `jumpOnly=true` to scroll all panes in your mother tab to a step (or `live`). |
| `choab_agent` | Launch or reuse a model-bound Pi sub-agent in your mother tab (`model="auto"`, role, alias, or full Pi model id), pin `CHOAB_CREATOR_PANE`/`CHOAB_BRAIN_PANE`, send the task, **verify Pi is running**, and auto-arm the Brain's sleep/wake inbox watcher. |
| `choab_inbox` | Brain-side sleep/wake mailbox: `action="sleep"` arms the live `fs.watch` watcher and immediately puts the Brain to sleep (`terminate: true`, 0 polling) until a report wakes it; `watch` arms without ending the turn; `drain` consumes now; `list` peeks; `stop` stops watching. |
| `choab_report` | Sub-agent completion/blocker exit ramp: atomically writes a `0444` JSON report to `$XDG_RUNTIME_DIR/choab-terminal/team/reports/`, updates the pane caption, and wakes the **creator brain** (via live mailbox watcher, or PTY notice fallback). |
| `choab_models` | Inspect all discovered Pi models with **Price vs. Efficacy** scores (`action="scores"` / `allModels=true`), calibrate scores (`set-score` / `remove-score`), set task-role routing (`set-role`, `set-rule`, `remove-rule`, `resolve`), manage layouts (`layouts`, `layouts-path`, `open-layout`, `close-layout`, `delete-layout`), toggle `--brain`/`--no-brain`, and read/write persistent memory. |

---

## Equivalent CLI Commands (`choab-terminal` / `choab`)

All sub-agent commands scope to your mother tab automatically via `CHOAB_PANE_ID` /
`CHOAB_TAB_ID` (override explicitly with `--from-pane <ID>` or `--tab-id <N>`):

```sh
choab-terminal list [--all-tabs]
choab-terminal pane [ID] [--id ID] [--cwd DIR] [--cmd CMD] [--title TEXT] [--height PX] [--model MODEL] [--split h|v]
choab-terminal send ID 'npm run lint' [--step T1]
choab-terminal --type ID 'partial text' [--step T1]
choab-terminal read ID [--tail 80]
choab-terminal title ID 'T1 · working'
choab-terminal stop ID                         # Ctrl+C interrupt
choab-terminal close ID                        # close pane (or tab if last pane)
choab-terminal move ID [TAB|new]               # move pane to another tab or a new tab
choab-terminal mark T1 'TASK: refactor' --state task|working|question|done
choab-terminal jump T1 | live
choab-terminal --brain | --no-brain

# Model Price-vs-Efficacy catalog & routing
choab-terminal models [--all] [--json]
choab-terminal model <fast|ui|reasoning|review|default|mode> <value>
choab-terminal model rule <pattern> <model>
choab-terminal model score <model_id> <efficacy> [input_cost] [output_cost] [best_for...]
choab-terminal model resolve [model|auto] [--task "desc"] [--pane ID] [--json]

# Layouts & persistent memory
choab-terminal layouts [list|path|open|close|delete|clear-recent] [NAME]
choab-terminal memory [list|get|set|rm] [key] [value]
```

Live runtime files live in `$XDG_RUNTIME_DIR/choab-terminal/`:
- `panes.json` — authoritative cross-tab metadata (`id`, `alias`, `spawnId`, `layoutId`, `tabId`, `tabIndex`, `role`, `isBrainTab`, `brainPaneId`, `creatorPaneId`, `cwd`, `busy`, `process`, `cmdline`, `status`, `model`).
- `<id>.txt` & `title-<id>` — per-pane painted scrollback mirror & status caption.
- `team/reports/*.json` (and `consumed/`) — atomic `0444` sub-agent reports.
- `team/watchers/<brain>.pid` — active Brain live-watcher PID markers.

Persistent app files live in `~/.config/choab-terminal/`:
- `config.json` (settings, workspaces, recent layouts, model routing & score overrides, memory)
- `layouts/*.json` (saved layout files)
- `themes.json` (user themes)

---

## Gotchas & Real Behavior

- **Errors return non-zero exit codes with stderr.** `choab-terminal` forwards errors
  over D-Bus via `printerr_literal` and exits non-zero when a pane id is missing from
  your mother tab. The extension also validates pane ids against `panes.json` scoped
  to your mother tab before sending.
- **Mirrors repaint lazily.** `<id>.txt` reflects what the pane last rendered on
  redraw — a full-screen TUI (like Pi) or hidden tab may mirror stale text. Trust
  `panes.json` (`process`, `cmdline`, `busy`, `model`) and `team/reports/*.json` over
  a mirror guess; for hard proof of shell output, write to a file and read it.
- **Every pane is a real shell.** Quote carefully when sending shell commands; use
  `choab_send(id="...", interrupt=true)` to rescue a stuck process.
- **Never send instructions to your tab's brain pane** (`role: "brain"`, e.g. `main`,
  `t1`, `t4`). Only the human or `choab_report` mailbox wakes the brain.
- **`send` presses Enter; `--type` (`enter=false`) does not.**

## Workflow Timeline Prefixes (optional, visual)

Lines printed in any pane starting with these prefixes are indexed into the tab's
**WORKFLOW** bar and right-edge minimap:

- `[STEP <id>] <desc>` — indexed step
- `TASK <id> …` / `REQ <id> …` — purple task milestone
- `QUESTION <id> …` / `⚑ …` — amber human-approval gate
- `RESULT <id> …` / `✔ …` — green resolved milestone

---

# Team Mode (Tab-Contained Brain + Sub-Agents)

## Model Selection Strategy (Price vs. Efficacy)

The Brain receives a live **Price vs. Efficacy** cheat sheet in `choab_agent`'s
guidelines on Turn 1, and can query all discovered Pi models anytime via
`choab_models(action="scores")` (or `allModels=true`).

- **eff (1–100%)**: coding/reasoning capability
- **$in/$out (1M)**: real token pricing from `~/.pi/agent/models-store.json` (`~` if estimated)
- **val (1–100%)**: price-vs-efficacy score (higher = best bang-for-buck)

Choose the **cheapest model with sufficient efficacy** for each subtask; escalate
only on genuine complexity or after two failures on one root cause; downshift for
mechanical verification, lint, and docs:

| alias / model id | eff | val | $in/$out (1M) | tier | best for |
|---|---:|---:|---:|:---:|---|
| `deepseek` (`commandcode/deepseek/deepseek-v4.1-flash`) | 82% | 92% | $0.30/$1.20 | `$` | fast, mechanical, boilerplate, docs, test scaffolding |
| `glm` (`commandcode/z-ai/glm-5.3-flash`) | 80% | 91% | ~$0.25/$1.00 | `$` | fast hotfixes, lint, quick mechanical edits |
| `muse` (`commandcode/meta/muse-ember`) | 84% | 92% | ~$0.40/$1.60 | `$` | UI/UX, CSS, GTK4, frontend polish, visual work |
| `argon` (`antigravity/gemini-4-argon`) | 93% | 95% | $0.75/$3.75 | `$$` | hard reasoning, architecture, parsers, Rust core |
| `deepseek/deepseek-v4-pro` | 90% | 89% | $1.32/$3.96 | `$$$` | strong backend coding & debugging |
| `antigravity/claude-sonnet-5-5` | 95% | 83% | $3.00/$15.00 | `$$$$` | complex full-stack refactoring & tricky bugs |
| `antigravity/claude-opus-5-5` | 99% | 82% | $5.00/$25.00 | `$$$$$` | frontier escalations & critical audits only |

Calibrate any model persistently via `choab_models(action="set-score", ...)` or
`choab-terminal model score <id> <efficacy> [input_cost] [output_cost] [best_for...]`.

---

## The Sleep & Wake Execution Loop

1. **Plan & dispatch (Brain):** Split the goal into parallel tasks with disjoint file
   ownership (cap at 3–4 Pi sub-agents per mother tab). Put detailed instructions in
   a task file and send a concise one-line prompt via `choab_agent`:
   ```
   choab_agent(id="apiDev", model="argon", cwd="/path/to/worktree", create=true,
     task="T1-api", prompt="Read docs/tasks/T1-api.md, implement it, run tests, then call choab_report.")
   ```
2. **Verify every sub-agent is running (Brain — mandatory):**
   - `choab_agent` checks `panes.json` (`process=pi`) and the mirror after sending
     the prompt and reports `Verification: RUNNING (...)` or returns an error.
   - If `Verification` fails or is unconfirmed, inspect immediately with `choab_panes`
     / `choab_read`, then retry or close (`choab_send(id="...", close=true)`) and
     respawn. Never assume a failed launch is running.
3. **Go to sleep (Brain — zero polling):**
   - Once all sub-agents in the wave are launched and verified running, call:
     ```
     choab_inbox(action="sleep")
     ```
   - `choab_inbox(action="sleep")` arms a live `fs.watch` + fallback timer on
     `$XDG_RUNTIME_DIR/choab-terminal/team/reports/`, registers the Brain's watcher
     PID, displays `💤 sleeping · waiting for sub-agents` in the footer, and returns
     `terminate: true` when no reports are waiting — ending the Brain's turn
     immediately with **0 extra tokens and 0 polling loops**.
4. **Sub-agent finishes & reports to its creator brain:**
   - Every sub-agent ends its task (or stops on a blocker/question) by calling:
     ```
     choab_report(from="<pane>", task="<task>", status="done|blocked|question",
       summary="<one line>", artifacts="<files/commits/tests>", details="<decisions/questions>")
     ```
   - `brain=` defaults automatically to the **creator brain** via
     `CHOAB_CREATOR_PANE` → `CHOAB_BRAIN_PANE` → `creatorPaneId` → mother tab's
     `role: "brain"`. Sub-agents NEVER contact another tab's active brain and NEVER
     hard-code `main`.
   - Writing the `0444` JSON report triggers the creator Brain's live `fs.watch`
     watcher, which atomically drains the report and calls `pi.sendUserMessage(...)`
     to **wake the sleeping Brain automatically**.
5. **Brain wakes, acts, and closes unneeded sub-agents:**
   - The Brain wakes up with a `[TEAM INBOX]` user message containing the report(s).
   - Verify/integrate the result.
   - If a sub-agent has an immediate follow-up in the same `cwd`, reuse it in place
     (`choab_agent` defaults to `mode="prompt"`, and switches models in place with
     `/model <id>` in <350 ms). Send `/new` first if switching to an unrelated domain.
   - **Close unneeded sub-agents promptly:** as soon as a sub-agent's task is complete
     and verified with no immediate follow-up queued, close its pane with:
     ```
     choab_send(id="<pane>", close=true)
     ```
   - If other sub-agents are still running, call `choab_inbox(action="sleep")` again
     to go back to sleep until the next report wakes you.
   - When all work is complete, close all remaining finished sub-agents, call
     `choab_inbox(action="stop")`, and present the final summary to the user.

---

## Task-File Template

```md
# <task id> — <one-line goal>

Worktree: <path>   Branch: <branch>   Pane: <id>

## You own (touch nothing else)
- path/to/file

## Contract / Invariants
<types / interfaces / requirements>

## Deliverables & Acceptance
1. ...
2. Run project verification/tests and record exact results.

## Report (end of task)
Call `choab_report(from="<pane>", brain="<creator-brain>", task="<task>", status="done", summary="<one line>", artifacts="<commits / test results>")` and stop.
Always report to your creator brain (`CHOAB_CREATOR_PANE` / mother tab brain), never another tab's active brain.
```

## Non-Negotiables

- **Tab-contained mother tab:** All sub-agent creation, lookup, commands, marks,
  and reports stay strictly inside the creator brain's mother tab.
- **Verify every launch:** Confirm `Verification: RUNNING` after every `choab_agent`
  dispatch before sleeping.
- **Sleep, never poll:** Call `choab_inbox(action="sleep")` after dispatching; let
  the live watcher wake the Brain automatically when reports arrive.
- **Close when unneeded:** Close finished sub-agents with `choab_send(id="<pane>", close=true)`
  as soon as no immediate follow-up is needed.
- **Always contact your creator brain:** Sub-agents report/ask ONLY their creator
  brain (`CHOAB_CREATOR_PANE` / `CHOAB_BRAIN_PANE` / mother tab `role: "brain"`),
  never another tab's active brain.
- **Exclusive file ownership:** Parallel sub-agents must never edit overlapping files
  or share a mutable git worktree.
- **Only the Brain watches the inbox:** Sub-agents write reports via `choab_report`
  and stop; they never call `choab_inbox`.
