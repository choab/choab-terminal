# Driving Grove from a shell (remote control, keystroke by keystroke)

How to make a *running* Grove window do things — run a command in a specific
terminal, interrupt it with a real Ctrl+C, launch a TUI, walk its own model
picker — from bash, a script, or an agent, without touching the mouse and
without a GUI-automation stack.

This document is written against the prototype (`python-ref/`, version 0.1.0) and
describes what the code actually does, including the parts that are surprising.
Everything below was verified against a live window; the evidence commands are
given so you can re-check them on your machine.

---

## 1. Quick reference

```sh
# is a Grove window running, and which build is it?
gdbus call --session --dest org.freedesktop.DBus \
  --object-path /org/freedesktop/DBus \
  --method org.freedesktop.DBus.ListNames | tr ',' '\n' | grep Grove

# focus a terminal by alias
grove --terminal admin

# type text at its prompt, without pressing Enter
grove --type admin "npm run dev"

# type text and press Enter (see §6: this appends LF, not CR)
grove --send admin "npm run dev"

# a real Ctrl+C in that terminal
grove --type admin $'\x03'

# helper used below, so the dev tree is used instead of the installed copy
G="env PYTHONPATH=/path/to/choab-terminal/python-ref python3 -m grove"
$G --send admin "pi"
```

There is **no IPC socket, no JSON API, no `--exec`** in 0.1.0. Everything is: a
second process forwards its argv over D-Bus to the running application, which
feeds bytes into the terminal's pty. Keep that sentence in mind — it explains
every limitation in §9.

---

## 2. How it works

```
your shell            primary (running Grove window)
   │                          │
   │ grove --send admin "x"   │
   ├──── D-Bus, app id ───────►│  GtkApplication.do_command_line(argv)
   │     io.github.aub.Grove  │        └─ self._pending_type = ("admin", "x", True)
   │                          │  do_activate() (idle)
   │                          │        └─ Window.type_terminal_id("admin", "x", True)
   │                          │              ├─ find_terminal("admin") ─► (layout, page, terminal)
   │                          │              ├─ activate_layout(layout)
   │                          │              ├─ layout.tab_view.set_selected_page(page)
   │                          │              ├─ terminal.grab_focus()
   │                          │              └─ terminal.feed_child(b"x\n")
   │                          │                     └─ VTE → pty master → line discipline
   │                          │                            → foreground process (bash, pi, vim, …)
   ▼                          ▼
exit 0, no output        window raises, bytes land as if typed
```

Relevant code:

| Piece | Where |
|---|---|
| app id, `HANDLES_COMMAND_LINE` | `python-ref/grove/app.py` (`Grove.__init__`) |
| argv parsing → `_pending_*` fields | `app.py`, `do_command_line()` |
| dispatch + "no terminal with id" message | `app.py`, `do_activate()` |
| alias lookup | `window.py`, `find_terminal()` |
| focus / feed | `window.py`, `focus_terminal_id()`, `type_terminal_id()` |
| bytes → pty | `terminal.py`, `feed_child()` / `pending_text` |
| per-terminal env | `terminal.py`, `spawn()` |

Consequences worth internalising:

1. **Bytes, not commands.** `feed_child()` writes to the pty *master*. The
   receiving program reads them from its stdin exactly as if a keyboard had
   produced them. Nothing is interpreted by Grove — no shell parsing, no quoting,
   no `&&`, no globbing. `--type admin "a b"` sends the three bytes `a`, space,
   `b`.
2. **The alias is the address.** Grove resolves `admin` across *all* layouts of
   *all* windows (`find_terminal()` iterates `self.layouts`). Loaded-but-hidden
   layouts are still alive, so a hidden terminal is reachable — and its output
   keeps accumulating.
3. **The primary's parser rules, not yours.** With `HANDLES_COMMAND_LINE`, the
   argv is parsed inside the already-running primary process. The client copy you
   execute is only a D-Bus client. A stale install that has no `--send` in its own
   `app.py` still forwards `--send` correctly to a newer primary (verified: the
   installed wrapper in `~/.local/bin/grove` forwards to a `dist` primary built
   from a tree containing the flag).
4. **Fire and forget.** See §8: the client exits 0 and says nothing, whatever
   happens.

---

## 3. Prerequisites and which build is running

The CLI acts on the **running** window; starting Grove from the terminal is a
side effect you want to avoid (see §9, "typo pops a window").

```sh
# 1. A window must exist.
gdbus call --session --dest org.freedesktop.DBus \
  --object-path /org/freedesktop/DBus \
  --method org.freedesktop.DBus.ListNames | tr ',' '\n' | grep -o 'io.github.aub.Grove'
```

If nothing is printed, the next `grove ...` call will *create* the window rather
than control one.

To identify the primary process and which tree it came from (portable install,
`dist/` tree, or the git checkout via `python-ref/`):

```sh
pgrep -af "python3 -m grove"
P=$(pgrep -f "python3 -m grove" | head -1)
tr '\0' '\n' < /proc/$P/environ | grep -E '^(PYTHONPATH|DISPLAY|WAYLAND_DISPLAY|XDG_SESSION_TYPE)='
readlink /proc/$P/cwd
```

`PYTHONPATH` is how Grove picks its module: `~/.local/share/grove` for the
installed tree (what `~/.local/bin/grove` sets), `dist/grove-terminal-0.1.0/lib`
for a portable tree, or `python-ref` for a dev checkout. Two different trees never
share a window — but they share the app id, so only the first one becomes primary.

Starting a dev build on purpose:

```sh
cd /path/to/choab-terminal
PYTHONPATH=python-ref python3 -m grove            # dev checkout
PYTHONPATH=dist/grove-terminal-0.1.0/lib python3 -m grove   # packaged tree
```

---

## 4. CLI reference

`grove --help` in the running build is the source of truth; this table adds the
semantics.

| Invocation | Effect |
|---|---|
| `grove` | present/raise the window (activate) |
| `grove FOLDER` | open a new tab with a shell in that folder; *no id*, so it is not reachable by alias until you give it one (§5). Use it for the active window; if none, a window is created |
| `grove FILE.json` | same as `--layout FILE.json` |
| `grove --layout FILE` / `-l` | load a layout document; its terminals get the `id`s written in it |
| `grove --layout FILE --mode run\|type\|skip\|ask` | pre-answer the "run the written commands?" question |
| `grove --layout FILE --edit` | open the layout in the editor instead of applying it |
| `grove --workspace NAME` / `-w` | open a saved workspace as a running layout |
| `grove --terminal ID` / `-t` | show the layout + tab holding that alias and grab keyboard focus. No bytes sent |
| `grove --type ID "TEXT"` | feed TEXT to that terminal, **no Enter** |
| `grove --send ID "TEXT"` | feed TEXT **+ LF** (`\n`). Not the same as pressing Enter — §6 |
| `grove --version` / `-V` | print version. Handled *inside* the primary, so a client usually sees nothing (§8) |
| `grove --help` / `-h` | print the help text, same caveat |

Parsing details (`app.py`, `do_command_line`):

- Missing argument values (`--type ID` with nothing after) print
  `grove: <flag> needs an id and text` instead of crashing.
- `--mode` without `--layout` prints `grove: --mode without --layout is ignored`.
- Unknown options print `grove: unknown option '...'` and are skipped; the rest of
  the argv is still processed.
- A bare argument that is not a folder prints `grove: not a folder: ...`;
  a `.json` path that does not exist falls into the same branch.
- Only one of `--send`/`--type`, and one of `--terminal`/`--layout`/`--workspace`,
  is kept per invocation: the fields are single slots, the last one parsed wins.
- These messages go to the *primary's* stderr — i.e. into the terminal that
  launched the window, not into your shell (§8).

---

## 5. Terminal aliases (`id`)

An alias is the only way to address a terminal. A tab opened by hand
(**Ctrl+Shift+T**, `new-tab` in `ACCELS`) has an empty alias and cannot be
targeted until you give it one.

Three ways to set one:

1. **Layout document** — the field is called `id`:

   ```json
   {"title": "dev",
    "layout": {"type": "split", "orientation": "h", "ratio": 0.6,
               "a": {"type": "terminal", "cwd": "~/proj/ouiners_web",
                     "id": "web", "command": "npm run dev", "mode": "run"},
               "b": {"type": "terminal", "cwd": "~", "id": "admin"}}}
   ```

   Load it with `grove --layout FILE` and both aliases exist immediately.

2. **GUI, per terminal** — right-click a terminal → the *"Terminal <id>"* dialog
   (`window.py`, `_edit_terminal_meta`) sets the alias **and** an optional
   per-terminal theme. This is how a terminal that was opened by hand gets an
   alias; nothing is written to disk until the session is saved (on exit).

3. **Saved state** — `~/.config/grove/config.json` → `session[].tabs[]` nodes keep
   `"id"` next to `cwd`/`command` (written by `Terminal.to_node()`), so a restored
   window comes back with its aliases. The file is written in `do_shutdown()`
   (only when `restore-session` is on, the default), so an alias set by hand is
   *not* on disk until the window is closed — the running instance holds it in
   memory only. A useful place to *discover* the previous session's aliases:

   ```sh
   python3 - <<'EOF'
   import json
   d = json.load(open("/home/$USER/.config/grove/config.json"))
   def walk(n):
       if isinstance(n, dict):
           if "id" in n: print(n["id"], "|", n.get("cwd"))
           for v in n.values(): walk(v)
       elif isinstance(n, list):
           for v in n: walk(v)
   walk(d.get("session") or [])
   EOF
   ```

Validation (`layouts.py`) — a rejected `id` makes the whole layout fail to load:

- single token: **no whitespace and no `/`**;
- **unique within a document** (`duplicate terminal id 'web' at tabs[0]...`);
- non-string ids are rejected.

Lookup semantics (`window.py`, `find_terminal`) — first match wins:

- scans `self.layouts` in order, then each layout's pages, then each pane group's
  terminals, in pane-tree order;
- returns the first terminal whose `terminal_id` equals the string. Duplicate
  aliases across *different* layouts (each validated only against itself) are
  therefore resolved by layout order, silently;
- exact, case-sensitive, no prefix matching, no globbing.

Discovering aliases of a live window without a config edit: the tab title is
rendered as `"<tab title> | <id>"` (`window.py`, `_label_page`) and the
right-click dialog shows the current alias — both are on screen only, so use a
screenshot (§8) or ask the person in front of the display.

---

## 6. Keystrokes: the byte table

`--type` takes text and encodes it as UTF-8, so anything you can put in an argv
element reaches the pty byte for byte. Bash's `$'...'` is the practical way to
produce control bytes.

| You want | Command | Bytes | Notes |
|---|---|---|---|
| Enter (submit) | `--type ID $'\r'` | `0d` CR | what a real Return key sends; **use this for TUIs** |
| Ctrl+C (interrupt) | `--type ID $'\x03'` | `03` ETX | line discipline → `SIGINT` to the foreground process group; the job dies like it would for a human, `^C` echoed, prompt returns |
| Ctrl+D (EOF) | `--type ID $'\x04'` | `04` EOT | |
| Ctrl+Z (suspend) | `--type ID $'\x1a'` | `1a` SUB | |
| Ctrl+L (clear) | `--type ID $'\x0c'` | `0c` FF | |
| Ctrl+U (kill line) | `--type ID $'\x15'` | `15` NAK | readline: delete from cursor to line start |
| Ctrl+A / Ctrl+E | `--type ID $'\x01'` / `$'\x05'` | `01` / `05` | readline home/end |
| Ctrl+R (rev-search) | `--type ID $'\x12'` | `12` DC2 | |
| Backspace | `--type ID $'\x7f'` | `7f` DEL | |
| Tab | `--type ID $'\t'` | `09` HT | completion in a shell; focus/scope toggle in TUIs |
| Esc | `--type ID $'\x1b'` | `1b` ESC | alone: cancel a dialog/picker |
| Up arrow | `--type ID $'\x1b[A'` | `1b 5b 41` | arrows/home/end/PageUp are escape *sequences*, not single bytes |
| Down arrow | `--type ID $'\x1b[B'` | | |
| Right / Left | `--type ID $'\x1b[C'` / `$'\x1b[D'` | | |
| Home / End | `--type ID $'\x1b[H'` / `$'\x1b[F'` | | xterm-style |
| Paste a block | `--type ID "$(cat file)"` | | embedded newlines are typed as-is; bracketed paste is **not** used |

These bytes go to the **program inside** the terminal. Grove's own shortcuts
(`Ctrl+Shift+T` new tab, `Ctrl+Shift+D`/`E` split right/down, `Ctrl+Alt+←/→`
next/previous pane, `Ctrl+Shift+W` close tab, `Ctrl+Shift+L` new layout, `Ctrl+,`
preferences — see `ACCELS` in `window.py`) are GTK window actions and **cannot**
be triggered by `--type`; drive the application with the CLI flags (§4) instead,
or paste those shortcuts by hand.

### The Enter trap: `--send` sends LF, not CR

`type_terminal_id(..., press_enter=True)` does
`payload = text + ("\n" if press_enter else "")` — i.e. **`0a` LF**. A real
Return key sends **`0d` CR**. Most line-oriented programs treat both as
"accept line" (bash, python REPL, npm), so `--send` is fine for shell commands.
Full-screen or multiline-aware interfaces do not:

- an Ink/React TUI (this is how `pi` behaves) inserts a **line break** in its
  composer instead of submitting, so `--send ID "/model"` left a two-line draft
  `/model\n` and nothing happened. `--type ID "/model"` + `--type ID $'\r'`
  submitted it.
- the same applies to the `mode: "run"` of a layout document, which also appends
  `\n` (`terminal.py`, `apply_command`).

Rule of thumb: **shell command → `--send`; anything interactive → `--type` plus an
explicit `$'\r'`.**

### Delays

Each CLI call is a separate D-Bus round trip and a separate write to the pty. TUIs
redraw asynchronously, so space keystrokes out:

- 0.3–0.8 s between keystrokes of the same interaction;
- 1.5–3 s after an `Enter` that opens a dialog or a new screen;
- poll nothing — if you need certainty, screenshot (§8).

Feeding a whole script of bytes in one `--type` call also works, but only when the
receiver is ready for all of it (bash: yes; a picker dialog: no).

---

## 7. Worked example (verified, end to end)

Goal: in a window whose terminal `admin` sits in `~/proj/ouiners_web`,
run the dev server, stop it like a human, start `pi` in that terminal, and switch
that Pi session to another model. Every step below is a single CLI call.

```sh
G="env PYTHONPATH=/path/to/choab-terminal/dist/grove-terminal-0.1.0/lib python3 -m grove"
```

### 7.1 Run the dev server

```sh
$G --send admin "npm run dev"
```

Verification from outside (see §8 — the CLI tells you nothing):

```sh
pgrep -af "npm run dev"            # → 461464 npm run dev
pgrep -af "node .*vite"            # → 461475 node .../ouiners_web/node_modules/.bin/vite
ps -o pid,ppid,tty,args -p <vite_pid>   # → tty = pts/13, ppid = the npm process
ss -ltnp | grep 5173               # → LISTEN 0.0.0.0:5173 users:(("node",pid=461475,...))
```

Getting the shell pid of a terminal (needed to prove *which* window did it):

```sh
V=$(pgrep -f "node .*vite" | head -1)     # child of npm, which is child of the shell
N=$(ps -o ppid= -p $V | tr -d ' ')
S=$(ps -o ppid= -p $N | tr -d ' ')
ps -o pid,ppid,tty,args -p $S             # → 460203 ... /bin/bash, pts/13
```

### 7.2 Interrupt it exactly like Ctrl+C

```sh
$G --type admin $'\x03'
```

The pty's line discipline raises `SIGINT` for the foreground job: npm and vite
exit, the shell prints `^C` and returns to the prompt. No `kill`, no PID
hunting, no risk of hitting the wrong process — the user's own gesture.

Verify:

```sh
pgrep -af "npm run dev" || echo "gone"     # gone
ss -ltn | grep 5173 || echo "port free"    # port free
ps -o pid,args -p 460203                   # shell still alive
```

> If you use `kill -INT -<pgid>` instead, you get the same signal but you are
> guessing which process group is in the foreground — `--type $'\x03'` cannot
> guess wrong.

### 7.3 Start an interactive TUI in it

```sh
$G --send admin "pi"
ps --ppid 460203 -o pid,args               # → 464069 pi   (foreground, pts/13)
```

Pin it down further if you like:

```sh
tr '\0' '\n' < /proc/464069/environ | grep -E '^(GROVE|TERM|COLORTERM)='
# GROVE=1            ← set by Grove in every terminal it spawns (terminal.py)
# TERM=xterm-256color
# COLORTERM=truecolor
```

`GROVE=1` is the cheap way for a script to know it is running inside a Grove
terminal; `TERM`/`COLORTERM` mean a full-color TUI is safe.

### 7.4 Walk the TUI's own picker (two-step, no newline)

```sh
$G --type  admin "/model"      # type only
$G --type  admin $'\r'         # Enter → the model selector opens
$G --type  admin "ember"       # filter → "No matching models" (see gotcha)
$G --type  admin $'\t'         # Tab → toggle picker scope  scoped → all
                               # → meta/muse-ember (Muse Ember (CC)) [commandcode]
$G --type  admin $'\r'         # select
```

Result proven on screen (screenshot, §8):

```
Model: meta/muse-ember
Commandcode · Muse Ember (CC) · 0/1.0M
```

**Gotcha.** The selector starts with scope `scoped`, and `scoped` is defined by
`enabledModels` in `~/.pi/agent/settings.json` — typically a single model. Any
other model is invisible until you press **Tab** (the hint line reads
`tab scope (all/scoped)`), or until you enable it in `/scoped-models` /
`enabledModels`.

**Second gotcha.** If you mistype the sequence, keystrokes land in the *composer*
instead of the picker and become a chat message. `$'\x15'` (Ctrl+U) clears a
draft; `$'\x1b'` cancels a picker/dialog. Cancel before re-typing.

---

## 8. Verifying what happened (there is no read-back)

The client is silent by design of `HANDLES_COMMAND_LINE`: it forwards argv and
returns. Evidence:

```sh
python3 -m grove --send nosuchid "echo hi"; echo "exit=$?"
# exit=0        ← no message, no error, no distinction from success
grove --send nosuchid "echo hi"; echo "exit=$?"
# exit=0
python3 -m grove --version               # prints nothing (handled in the primary)
```

The `grove: no terminal with id 'nosuchid'` / `grove: unknown option ...` strings
are written to the **primary's** stderr — the terminal that launched the window.
So: assume nothing, verify out of band.

**a. Process evidence** (strongest, cheapest).

```sh
pgrep -af "npm run dev"
ps -eo pid,ppid,tty,pgid,args | grep -E "pts/13|grove"
ss -ltnp | grep :5173
readlink /proc/<pid>/cwd
```

**b. Screen evidence** (only way to see a TUI's state). Anything that screenshots
your session works; on KDE/Wayland:

```sh
spectacle -b -n -f -o /tmp/shot.png            # background, no notification, full screen
magick /tmp/shot.png -crop 1300x520+0+780 +repage -resize 150% /tmp/crop.png
```

Then read the crop (an agent with image input can look at it). Tips: crop the
terminal area only, scale 150 % or more for small fonts, and take a fresh shot
after every step that changes the screen.

**c. On-disk evidence.** Layouts in `~/.config/grove/layouts/*.json`; the session
in `~/.config/grove/config.json` (`session[]`, written at shutdown when
`restore-session` is on); per-window settings in the same `config.json`.
Remember that a *live* alias set through the right-click dialog exists only in
that process' memory until shutdown.

---

## 9. Limitations and pitfalls

| # | Behaviour | Consequence / workaround |
|---|---|---|
| 1 | No socket/API, only argv forwarding | One action per invocation, no batching, no state query |
| 2 | Silent success *and* silent failure, always exit 0 | Verify with `ps`/`ss`/screenshot (§8) |
| 3 | No read-back of terminal content | Cannot scrape output; screenshot, or make the command write to a file (`cmd > /tmp/out`) and read the file |
| 4 | `--send` appends **LF**, not CR | Use `--type` + `$'\r'` for TUIs and multiline-aware prompts |
| 5 | Unknown alias → window is presented, nothing typed | A typo looks identical to success; check the alias first (`--terminal ID` won't tell you either) |
| 6 | No instance running → the call *activates* a window | A cron job or a script with a typo silently opens a GUI window. Guard with the D-Bus name check (§3) |
| 7 | Aliases are runtime state | Set them from a layout document (`"id"`) or the right-click dialog; a tab opened with Ctrl+Shift+T has none |
| 8 | Duplicate aliases across layouts: first match wins | Keep aliases globally unique, even though validation only enforces per-document uniqueness |
| 9 | Hidden layouts keep running | A "missing" alias may live in another layout/window; `--terminal ID` will switch to it |
| 10 | Shell not up yet at load time | Text is queued in `pending_text` and written after 650 ms; the queued payload keeps its bytes, but a *bare* `type`-mode layout command is only the text (Enter never delivered) — press Enter yourself |
| 11 | No queueing between calls | Two `--send` invocations racing interleave bytes mid-line |
| 12 | Args are argv: no NUL, no arbitrary binary | Use `$'\x..'` escapes for control bytes; for real binary use a file + `xxd -r -p` inside the terminal |
| 13 | Nothing is typed by the compositor | Works on Wayland and over SSH-to-GUI alike — the bytes go through the pty, not through XTEST/uinput |
| 14 | Terminal size is whatever the pane is | A TUI wraps at the pane width; a screenshot is the only way to know the width |
| 15 | Exit status of the *job* is invisible | `cmd; echo EXIT=$? > /tmp/status` inside the terminal, then read the file |

---

## 10. Notes for the Rust port

The prototype's CLI is a thin, useful contract; the port should keep the
keystroke-level semantics but can remove the sharp edges:

- **Keep**: alias addressing (`--terminal`/`--type`/`--send`), the byte-faithful
  feed, per-terminal `GROVE=1`, layouts carrying `id`, hidden layouts staying
  alive.
- **Fix**: a real control channel (unix socket in `$XDG_RUNTIME_DIR` or D-Bus
  methods) with a **response** and a **non-zero exit** on unknown alias; a `--wait`
  that returns after the job exits with its status; a `--capture`/`--tail` that
  reads the headless screen model (`alacritty_terminal` already holds the grid, so
  this is nearly free); an explicit `--enter` that sends **CR** (and a documented
  `--send-lf` if something really needs LF); a `grove ids` listing; keysym-based
  `--key ctrl-c|tab|esc|up|…` instead of raw bytes in argv; optional `--json`
  output for tools.
- **Document**: the CR/LF distinction, the scope/`enabledModels` class of
  picker gotchas (they are not Grove's, but they bite every automation that walks
  a UI), and the "verify out of band" habit that this prototype forces.

---

## 11. Field notes from writing this document

Concrete things that went wrong, in the order they went wrong — they are the
cheapest lessons to inherit:

1. `grove` resolves to the installed tree (`~/.local/bin/grove` →
   `~/.local/share/grove`); the dev tree needs `PYTHONPATH=...`. The *client*
   copy turned out not to matter (the primary parses argv), but knowing which
   tree is primary decides which features exist.
2. `--send ID "/model"` produced `/model` followed by a **blank line** in the
   composer: LF ≠ Enter. Two-step control (`--type` then `$'\r'`) is the reliable
   pattern.
3. Typing `Tab` while a picker was closed inserted a newline into the composer
   instead of switching scope — always establish *which widget has focus* before
   sending a control byte; a screenshot is the only way to know.
4. A `--send` to the wrong-but-existing alias is indistinguishable from a good
   one: silence. The process table (`ps --ppid <shell>`) was what settled it.
5. Screen evidence beats log evidence for TUIs: `spectacle` + crop + zoom made the
   difference between "it worked" and "the text went into the wrong box" obvious.
