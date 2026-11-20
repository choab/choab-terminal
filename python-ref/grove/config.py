"""Settings, workspaces and session state for Grove.

Everything lives in one JSON file (~/.config/grove/config.json) so it can be
edited by hand as well as from the preferences dialog:

    {
      "settings":    { ...appearance, shell, behaviour... },
      "workspaces":  { "name": {"tree": <layout>, "created": "..."} },
      "session":     [ {"tabs": [<layout>, ...], "size": [w, h]}, ... ]
    }

A <layout> is either

    {"type": "term", "cwd": "/home/me/proj", "command": "npm run dev"}
    {"type": "split", "orientation": "h", "ratio": 0.5,
     "a": <layout>, "b": <layout>}
"""

from __future__ import annotations

import json
import os
import tempfile
import time
from pathlib import Path

APP_ID = "io.github.aub.Grove"
APP_NAME = "Grove"
VERSION = "0.1.0"

CONFIG_DIR = Path(os.environ.get("XDG_CONFIG_HOME") or (Path.home() / ".config")) / "grove"
CONFIG_FILE = CONFIG_DIR / "config.json"

DEFAULT_SETTINGS = {
    # appearance
    "theme": "dracula",           # a theme id from themes.py, or "system"
    "theme-chosen": False,       # set once the user picks a theme themselves
    "schema": 3,                 # bumped when a migration has to run once
    "font": "Adwaita Mono 11",
    "font-scale": 1.0,
    "opacity": 1.0,
    "padding": 10,                # px around the text inside a terminal
    "cursor-shape": "block",      # block | ibeam | underline
    "cursor-blink": True,
    "bell": "visual",             # visual | none
    # shell and startup
    "shell": "",                  # empty -> $SHELL
    "start-dir": "~",             # where new terminals start
    "scrollback": 20000,
    "keep-open": True,            # after a saved command ends, drop to a shell
    "close-on-exit": True,        # typing exit closes the pane/tab/window
    "confirm-close": False,       # ask before closing a tab with a running process
    # sidebar / window
    "show-sidebar": True,
    "sidebar-width": 173,        # px; 2/3 of the 260 px the first build used
    "sidebar-page": "files",      # files | layouts
    "show-hidden": False,
    "restore-session": True,
}


def _deep_merge(base, extra):
    out = dict(base)
    for key, value in (extra or {}).items():
        if isinstance(value, dict) and isinstance(out.get(key), dict):
            out[key] = _deep_merge(out[key], value)
        else:
            out[key] = value
    return out


class Config:
    def __init__(self, path: Path = CONFIG_FILE):
        self.path = Path(path)
        self.data = {"settings": dict(DEFAULT_SETTINGS), "workspaces": {},
                     "snippets": [], "session": []}
        self.load()

    # -- disk ------------------------------------------------------------
    def load(self):
        try:
            raw = json.loads(self.path.read_text(encoding="utf-8"))
        except FileNotFoundError:
            self.save()
            return
        except (OSError, ValueError):
            # keep the broken file around, start from defaults. Never overwrite
            # a previous backup: keep .json.broken, then .broken-1, -2, ...
            try:
                backup = self.path.with_suffix(".json.broken")
                count = 1
                while backup.exists():
                    backup = self.path.with_suffix(f".json.broken-{count}")
                    count += 1
                self.path.rename(backup)
            except OSError:
                pass
            self.save()
            return
        if isinstance(raw, dict):
            stored = dict(raw.get("settings") or {})
            raw["settings"] = _deep_merge(DEFAULT_SETTINGS, stored)
            # drop keys from earlier builds
            raw["settings"].pop("sidebar-fraction", None)
            raw["settings"].pop("terminal-theme", None)
            self._migrate(raw["settings"], stored.get("schema"))
            self.data = raw
        for key in ("workspaces", "snippets", "session"):
            self.data.setdefault(key, {} if key == "workspaces" else [])

    @staticmethod
    def _migrate(settings: dict, stored_version):
        """One-off upgrades between settings schemas."""
        try:
            version = int(stored_version or 1)
        except (TypeError, ValueError):
            version = 1
        if version < 2:
            # the theme used to be split into "theme" + "terminal-theme", and
            # following the desktop gave a light terminal on a light desktop;
            # the first build with the merged catalogue defaults to dark
            if settings.get("theme") == "system":
                settings["theme"] = "dracula"
        if version < 3:
            # a build in between wrote schema 2 without converting the theme
            if settings.get("theme") == "system" and not settings.get("theme-chosen"):
                settings["theme"] = "dracula"
        try:
            settings["sidebar-width"] = int(float(settings.get("sidebar-width") or 173))
        except (TypeError, ValueError):
            settings["sidebar-width"] = 173
        # an old preferences build stored the bell as a bool via a SwitchRow
        if settings.get("bell") is False:
            settings["bell"] = "none"
        elif settings.get("bell") is True:
            settings["bell"] = "visual"
        settings["schema"] = 3

    def save(self):
        self.path.parent.mkdir(parents=True, exist_ok=True)
        payload = json.dumps(self.data, indent=2, sort_keys=False) + "\n"
        fd, tmp = tempfile.mkstemp(dir=self.path.parent, prefix=".config-", suffix=".json")
        try:
            with os.fdopen(fd, "w", encoding="utf-8") as handle:
                handle.write(payload)
            os.replace(tmp, self.path)
        except BaseException:
            try:
                os.unlink(tmp)
            except OSError:
                pass
            raise

    # -- settings --------------------------------------------------------
    @property
    def settings(self) -> dict:
        return self.data["settings"]

    def get(self, key, default=None):
        return self.settings.get(key, DEFAULT_SETTINGS.get(key, default))

    def set(self, key, value, save=True):
        if self.settings.get(key) == value:
            return
        self.settings[key] = value
        if save:
            self.save()

    # -- workspaces ------------------------------------------------------
    @property
    def workspaces(self) -> dict:
        return self.data["workspaces"]

    def save_workspace(self, name: str, tabs: list):
        self.workspaces[name] = {"tabs": tabs, "created": time.strftime("%Y-%m-%d %H:%M")}
        self.save()

    def delete_workspace(self, name: str):
        if self.workspaces.pop(name, None) is not None:
            self.save()

    # -- snippets --------------------------------------------------------
    @property
    def snippets(self) -> list:
        return self.data.setdefault("snippets", [])

    def add_snippet(self, name: str, command: str):
        command = (command or "").strip()
        if not command:
            return
        name = (name or command.split()[0]).strip()
        for snippet in self.snippets:
            if snippet.get("name") == name:
                snippet["command"] = command
                self.save()
                return
        self.snippets.append({"name": name, "command": command})
        self.save()

    def remove_snippet(self, name: str):
        self.data["snippets"] = [s for s in self.snippets if s.get("name") != name]
        self.save()

    # -- session ---------------------------------------------------------
    def store_session(self, windows: list):
        self.data["session"] = windows
        self.save()

    @property
    def session(self) -> list:
        return self.data.get("session") or []

    def clear_session(self):
        self.data["session"] = []
        self.save()


def start_directory(config: Config) -> str:
    raw = str(config.get("start-dir") or "~").strip() or "~"
    raw = os.path.expandvars(os.path.expanduser(raw))
    return raw if os.path.isdir(raw) else str(Path.home())


def shell_path(config: Config) -> str:
    shell = (config.get("shell") or "").strip() or os.environ.get("SHELL") or "/bin/bash"
    return shell if os.path.exists(shell) else "/bin/bash"


def layout_terminals(tree: dict) -> list:
    """Flatten a layout tree into its terminal nodes (depth first)."""
    if not isinstance(tree, dict):
        return []
    if tree.get("type") == "split":
        return layout_terminals(tree.get("a")) + layout_terminals(tree.get("b"))
    return [tree] if tree.get("type", "term") == "term" else []


def workspace_tabs(entry) -> list:
    """Workspaces store a list of tab layouts; older ones stored one tree."""
    if not isinstance(entry, dict):
        return []
    if entry.get("tabs"):
        return [tab for tab in entry["tabs"] if isinstance(tab, dict)]
    tree = entry.get("tree")
    return [tree] if isinstance(tree, dict) else []


def workspace_summary(entry) -> str:
    tabs = workspace_tabs(entry)
    terms = [term for tab in tabs for term in layout_terminals(tab)]
    if not terms:
        return "empty"
    dirs = []
    for term in terms:
        cwd = term.get("cwd") or ""
        home = str(Path.home())
        if cwd.startswith(home):
            cwd = "~" + cwd[len(home):]
        if cwd and cwd not in dirs:
            dirs.append(cwd)
    folder = ", ".join(dirs[:2]) + (" +%d" % (len(dirs) - 2) if len(dirs) > 2 else "")
    cmd = sum(1 for t in terms if t.get("command"))
    bits = []
    if len(tabs) > 1:
        bits.append(f"{len(tabs)} tabs")
    bits.append(f"{len(terms)} terminal" + ("s" if len(terms) != 1 else ""))
    if cmd:
        bits.append(f"{cmd} with a command")
    if folder:
        bits.append(folder)
    return " · ".join(bits)
