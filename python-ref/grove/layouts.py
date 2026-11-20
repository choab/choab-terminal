"""Layout documents: a JSON file describing terminals, their placement and
commands — and whether those commands are executed or only typed.

A layout file looks like this:

{
  "format": "grove-layout",
  "version": 1,
  "name": "dev-web",
  "commands": "ask",
  "window": {"width": 1150, "height": 740, "sidebar": 173},
  "tabs": [
    {"title": "web",
     "layout": {"type": "split", "orientation": "h", "ratio": 0.62,
                "a": {"type": "terminal", "cwd": "~/proj",
                      "command": "npm run dev", "mode": "run"},
                "b": {"type": "terminal", "cwd": "~/proj"}}}
  ]
}

`commands` is the document default and is one of:

  "ask"   ask every time the layout is loaded (default)
  "run"   start each command as soon as the terminal exists
  "type"  write the command into the terminal, without pressing Enter
  "skip"  ignore the commands, just open shells in the right folders

A terminal node may override it with its own "mode". Older session-shaped
trees ({"type": "term", ...}) are accepted and normalised.
"""

from __future__ import annotations

import json
import os
from pathlib import Path

FORMAT = "grove-layout"
VERSION = 1
MODES = ("ask", "run", "type", "skip")
DOCUMENT_KEYS = {"format", "version", "name", "commands", "window", "tabs"}
TAB_KEYS = {"title", "layout"}
TERMINAL_KEYS = {"type", "cwd", "command", "mode", "title", "id", "theme"}
SPLIT_KEYS = {"type", "orientation", "ratio", "a", "b"}

DEFAULT_DIR = Path(os.environ.get("XDG_CONFIG_HOME") or (Path.home() / ".config")) / "grove" / "layouts"

HELP = """\
A layout is JSON with a tab per entry and a pane tree inside each tab.

  {"format": "grove-layout", "version": 1,
   "name": "dev-web", "commands": "run",
   "window": {"width": 1150, "height": 740, "sidebar": 173},
   "tabs": [
     {"title": "web", "layout": {
        "type": "split", "orientation": "h", "ratio": 0.6,
        "a": {"type": "terminal", "cwd": "~/web", "command": "npm run dev"},
        "b": {"type": "terminal", "cwd": "~/web"}}},
     {"title": "logs", "layout": {"type": "terminal", "cwd": "/var/log",
                                  "command": "journalctl -f", "mode": "type"}}
   ]}

keys
  commands   ask | run | type | skip      default for every command
  tabs[].title                            tab label
  tabs[].layout                           terminal or split node
  node type=terminal   cwd, command, mode, title, id, theme
  node type=split      orientation h|v, ratio 0.1-0.9, a, b
  mode        ask | run | type | skip     per-terminal override
  id          short alias for this terminal, e.g. "web" or "t1"; tabs show
              "<tab> | <id>" and tools can address it as grove --terminal <id>
  theme       theme id for this terminal only, e.g. "dracula"; omit or
              "inherit" to follow the window theme

"type" writes the command at the prompt without running it; "skip" ignores the
command entirely. "~" and $VARS are expanded in cwd.
"""


class LayoutError(Exception):
    pass


# -- reading / writing ---------------------------------------------------
def read_file(path: str | Path) -> dict:
    try:
        raw = Path(path).read_text(encoding="utf-8")
    except OSError as exc:
        raise LayoutError(f"cannot read {path}: {exc}") from exc
    try:
        document = json.loads(raw)
    except ValueError as exc:
        raise LayoutError(f"{path}: not valid JSON ({exc})") from exc
    problems = validate(document)
    if problems:
        raise LayoutError(problems[0])
    return normalise(document)


def write_file(path: str | Path, document: dict):
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(pretty(document), encoding="utf-8")


def pretty(document: dict) -> str:
    return json.dumps(document, indent=2, ensure_ascii=False) + "\n"


def default_dir() -> Path:
    DEFAULT_DIR.mkdir(parents=True, exist_ok=True)
    return DEFAULT_DIR


def list_layouts() -> list[Path]:
    directory = default_dir()
    seen: dict[str, Path] = {}
    for p in sorted(directory.glob("*.json")):
        seen.setdefault(str(p), p)
    return sorted(seen.values())


# -- validation ----------------------------------------------------------
def validate(document) -> list[str]:
    problems: list[str] = []
    if not isinstance(document, dict):
        return ["the document must be a JSON object"]
    if document.get("format") not in (None, FORMAT):
        problems.append(f"format should be {FORMAT!r}, found {document.get('format')!r}")
    if document.get("version") not in (None, VERSION):
        problems.append(f"unsupported version {document.get('version')!r} (this build reads {VERSION})")
    for key in sorted(set(document) - DOCUMENT_KEYS):
        problems.append(f"unknown key {key!r} in the document")
    if document.get("commands") not in (None, *MODES):
        problems.append(f"commands must be one of {', '.join(MODES)}")
    window = document.get("window")
    if window is not None:
        if not isinstance(window, dict):
            problems.append("window must be an object")
        else:
            for key in ("width", "height", "sidebar"):
                if key in window and (isinstance(window[key], bool)
                                      or not isinstance(window[key], (int, float))):
                    problems.append(f"window.{key} must be a number")
    tabs = document.get("tabs")
    if tabs is None and "layout" in document:
        tabs = [{"layout": document["layout"]}]
    if not isinstance(tabs, list) or not tabs:
        problems.append("tabs must be a non-empty list")
        return problems
    seen_ids: dict[str, str] = {}
    for index, tab in enumerate(tabs):
        where = f"tabs[{index}]"
        if not isinstance(tab, dict):
            problems.append(f"{where} must be an object")
            continue
        for key in sorted(set(tab) - TAB_KEYS):
            problems.append(f"unknown key {key!r} in {where}")
        tree = tab.get("layout", tab if tab.get("type") else None)
        if tree is None:
            problems.append(f"{where}.layout is missing")
            continue
        problems.extend(_validate_node(tree, f"{where}.layout"))
        for tool_id, at in _collect_ids(tree, f"{where}.layout"):
            if tool_id in seen_ids:
                problems.append(f"duplicate terminal id {tool_id!r} at {at}"
                                f" (first used at {seen_ids[tool_id]})")
            else:
                seen_ids[tool_id] = at
    return problems


def _collect_ids(node, where: str) -> list[tuple[str, str]]:
    if not isinstance(node, dict):
        return []
    if node.get("type") == "split":
        found = []
        for side in ("a", "b"):
            if side in node:
                found.extend(_collect_ids(node[side], f"{where}.{side}"))
        return found
    tool_id = node.get("id")
    return [(tool_id, where)] if tool_id else []


def _validate_node(node, where: str) -> list[str]:
    problems: list[str] = []
    if not isinstance(node, dict):
        return [f"{where} must be an object"]
    kind = node.get("type", "terminal")
    if kind in ("terminal", "term"):
        for key in sorted(set(node) - TERMINAL_KEYS):
            problems.append(f"unknown key {key!r} in {where} (terminals take "
                            "cwd, command, mode, title, id, theme)")
        if "cwd" in node and not isinstance(node["cwd"], str):
            problems.append(f"{where}.cwd must be a string")
        if "command" in node and not isinstance(node["command"], str):
            problems.append(f"{where}.command must be a string")
        if node.get("mode") not in (None, *MODES):
            problems.append(f"{where}.mode must be one of {', '.join(MODES)}")
        if "id" in node and node["id"] not in (None, ""):
            tool_id = node["id"]
            if not isinstance(tool_id, str):
                problems.append(f"{where}.id must be a string")
            elif any(ch.isspace() for ch in tool_id) or "/" in tool_id:
                problems.append(f"{where}.id {tool_id!r} must be a single token"
                                " (no spaces, no /)")
        if "theme" in node and node["theme"] not in (None, "", "inherit", "system"):
            # imported lazily to keep themes independent of layouts
            try:
                from .themes import THEMES
            except ImportError:  # pragma: no cover - themes always exists
                THEMES = {}
            if node["theme"] not in THEMES:
                problems.append(f"{where}.theme {node['theme']!r} is not a known theme")
        return problems
    if kind == "split":
        for key in sorted(set(node) - SPLIT_KEYS):
            problems.append(f"unknown key {key!r} in {where} (splits take "
                            "orientation, ratio, a, b)")
        orientation = node.get("orientation", "h")
        if orientation not in ("h", "v", "horizontal", "vertical"):
            problems.append(f"{where}.orientation must be h or v")
        ratio = node.get("ratio", 0.5)
        if (isinstance(ratio, bool) or not isinstance(ratio, (int, float))
                or not 0.05 <= float(ratio) <= 0.95):
            problems.append(f"{where}.ratio must be a number between 0.05 and 0.95")
        for side in ("a", "b"):
            if side not in node:
                problems.append(f"{where}.{side} is missing (a split needs both sides)")
            else:
                problems.extend(_validate_node(node[side], f"{where}.{side}"))
        return problems
    problems.append(f"{where}.type must be 'terminal' or 'split'")
    return problems


# -- normalising ---------------------------------------------------------
def normalise(document: dict) -> dict:
    """Fill in defaults and accept the older session shape."""
    out = dict(document)
    out["format"] = FORMAT
    out["version"] = VERSION
    out.setdefault("name", "layout")
    out.setdefault("commands", "ask")
    tabs = out.get("tabs")
    if tabs is None and "layout" in out:
        tabs = [{"layout": out.pop("layout")}]
    out["tabs"] = [
        {"title": tab.get("title") or f"tab {index + 1}",
         "layout": _normalise_node(tab.get("layout", tab))}
        for index, tab in enumerate(tabs or [])
    ]
    return out


def _normalise_node(node: dict) -> dict:
    kind = node.get("type", "terminal")
    if kind == "split":
        orientation = node.get("orientation", "h")
        return {
            "type": "split",
            "orientation": "v" if orientation in ("v", "vertical") else "h",
            "ratio": float(node.get("ratio", 0.5)),
            "a": _normalise_node(node["a"]),
            "b": _normalise_node(node["b"]),
        }
    out = {"type": "terminal", "cwd": node.get("cwd") or "~",
           "command": node.get("command") or ""}
    for key in ("title", "mode", "id", "theme"):
        if node.get(key):
            out[key] = node[key]
    return out


# -- document <-> window -------------------------------------------------
def document_from_state(name: str, tabs: list, commands: str = "ask",
                        size: tuple | None = None, sidebar: int | None = None) -> dict:
    """Build a layout document from a window's serialised tabs."""
    document = {
        "format": FORMAT,
        "version": VERSION,
        "name": name,
        "commands": commands if commands in MODES else "ask",
        "tabs": [{"title": f"tab {index + 1}", "layout": _from_tree(tree)}
                 for index, tree in enumerate(tabs) if tree],
    }
    if size:
        document["window"] = {"width": size[0], "height": size[1]}
        if sidebar:
            document["window"]["sidebar"] = sidebar
    return document


def _from_tree(tree: dict) -> dict:
    if tree.get("type") == "split":
        return {"type": "split", "orientation": tree.get("orientation", "h"),
                "ratio": round(float(tree.get("ratio") or 0.5), 3),
                "a": _from_tree(tree.get("a") or {}),
                "b": _from_tree(tree.get("b") or {})}
    node = {"type": "terminal", "cwd": tree.get("cwd") or "~",
            "command": tree.get("command") or ""}
    for key in ("mode", "id", "theme", "title"):
        if tree.get(key):
            node[key] = tree[key]
    return node


def state_from_document(document: dict, mode: str | None = None) -> dict:
    """Turn a document into the window's session shape (tabs of pane trees),
    resolving the run/type/skip decision per terminal."""
    document = normalise(document)
    default = mode if mode in MODES and mode != "ask" else document.get("commands", "ask")
    if default == "ask":
        default = "run"
    return {
        "tabs": [_resolve_node(tab["layout"], default) for tab in document["tabs"]],
        "size": [int(document.get("window", {}).get("width") or 1150),
                 int(document.get("window", {}).get("height") or 740)],
        "sidebar": document.get("window", {}).get("sidebar"),
        "name": document.get("name"),
    }


def _resolve_node(node: dict, default: str) -> dict:
    if node.get("type") == "split":
        return {"type": "split", "orientation": node["orientation"],
                "ratio": node["ratio"],
                "a": _resolve_node(node["a"], default),
                "b": _resolve_node(node["b"], default)}
    node_mode = node.get("mode") if node.get("mode") not in (None, "ask") else default
    resolved = {"type": "term", "cwd": node.get("cwd") or "~",
                "command": node.get("command") or "", "mode": node_mode}
    for key in ("id", "theme", "title"):
        if node.get(key):
            resolved[key] = node[key]
    return resolved


def has_commands(document: dict) -> bool:
    def walk(node):
        if node.get("type") == "split":
            return walk(node["a"]) or walk(node["b"])
        return bool(node.get("command"))

    document = normalise(document)
    return any(walk(tab["layout"]) for tab in document["tabs"])
