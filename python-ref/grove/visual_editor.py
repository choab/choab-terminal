"""Visual layout builder: tabs, panes, folders, commands and snippets.

It edits the same document dict the JSON editor shows, so the two views are
always the same file: the JSON text is the source of truth, this is a friendly
way of writing it.

Grammar recap (see layouts.py):

    node  := {"type": "terminal", "cwd": str, "command": str, "mode"?: str}
           | {"type": "split", "orientation": "h"|"v", "ratio": float,
              "a": node, "b": node}

A node is addressed by a path: (tab_index, ("a", "b", ...)) — the empty path is
the tab's root node.
"""

from __future__ import annotations

import copy

from gi.repository import Adw, Gio, GLib, Gtk

from . import layouts

MODES = [("Ask when opened", "ask"), ("Run", "run"), ("Type only", "type"), ("Skip", "skip")]


def resolve(document: dict, tab_index: int, path: tuple) -> dict | None:
    node = document["tabs"][tab_index]["layout"]
    for step in path:
        if not isinstance(node, dict) or node.get("type") != "split":
            return None
        node = node.get(step)
    return node


def resolve_root_walk(document: dict, tab_index: int, path: tuple):
    node = document["tabs"][tab_index]["layout"]
    for step in path[:-1]:
        if not isinstance(node, dict):
            return None, None
        node = node.get(step)
    return node, (path[-1] if path else None)


def new_terminal(cwd: str = "~") -> dict:
    return {"type": "terminal", "cwd": cwd, "command": ""}


class PaneCard(Gtk.Frame):
    """One terminal in the visual editor."""

    def __init__(self, builder: "LayoutBuilder", tab_index: int, path: tuple, node: dict,
                 number: int):
        super().__init__()
        self.builder = builder
        self.tab_index = tab_index
        self.path = path
        self.node = node
        self.add_css_class("grove-pane-card")

        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6)
        box.set_margin_top(8)
        box.set_margin_bottom(8)
        box.set_margin_start(8)
        box.set_margin_end(8)

        # title row -----------------------------------------------------
        top = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=6)
        title = Gtk.Entry()
        title.set_text(node.get("title") or f"Terminal {number}")
        title.set_width_chars(6)
        title.set_max_width_chars(12)
        title.set_hexpand(True)
        title.add_css_class("heading")
        title.connect("changed", lambda entry: builder.set_field(path, "title",
                                                                 entry.get_text()))
        top.append(title)

        mode = Gtk.DropDown.new_from_strings([label for label, _ in MODES])
        values = [value for _, value in MODES]
        current = node.get("mode") or builder.document.get("commands") or "run"
        mode.set_selected(values.index(current) if current in values else 0)
        mode.set_tooltip_text("What to do with this command on apply")
        mode.connect("notify::selected",
                     lambda drop, _p: builder.set_field(
                         path, "mode", values[drop.get_selected()]))
        top.append(mode)

        split_right = Gtk.Button(icon_name="object-flip-horizontal-symbolic")
        split_right.set_tooltip_text("Split this pane side by side")
        split_right.add_css_class("flat")
        split_right.connect("clicked", lambda *_a: builder.split(path, "h"))
        top.append(split_right)

        split_down = Gtk.Button(icon_name="object-flip-vertical-symbolic")
        split_down.set_tooltip_text("Split this pane top / bottom")
        split_down.add_css_class("flat")
        split_down.connect("clicked", lambda *_a: builder.split(path, "v"))
        top.append(split_down)

        remove = Gtk.Button(icon_name="user-trash-symbolic")
        remove.set_tooltip_text("Remove this pane")
        remove.add_css_class("flat")
        remove.connect("clicked", lambda *_a: builder.remove(path))
        top.append(remove)
        box.append(top)

        # terminal id / theme ------------------------------------------
        meta = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=6)
        meta.append(Gtk.Label(label="ID", xalign=0))
        id_entry = Gtk.Entry()
        id_entry.set_text(node.get("id") or "")
        id_entry.set_placeholder_text(f"e.g. t{number}")
        id_entry.set_width_chars(8)
        id_entry.set_max_width_chars(14)
        id_entry.set_tooltip_text("Alias tools/agents can address: grove --terminal <id>")
        id_entry.connect("changed", lambda entry: builder.set_field(
            path, "id", entry.get_text().strip()))
        meta.append(id_entry)
        from .themes import ORDER as THEME_ORDER, names as theme_names
        theme_labels = ["Inherit"] + theme_names()
        theme_values = [""] + list(THEME_ORDER)
        theme_combo = Gtk.DropDown.new_from_strings(theme_labels)
        theme_combo.set_selected(theme_values.index(node.get("theme"))
                                  if node.get("theme") in theme_values else 0)
        theme_combo.set_tooltip_text("Theme for this terminal only")
        theme_combo.connect("notify::selected",
                            lambda drop, _p: builder.set_field(
                                path, "theme", theme_values[drop.get_selected()]))
        meta.append(theme_combo)
        box.append(meta)

        # folder row ----------------------------------------------------
        folder = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=6)
        folder.append(Gtk.Label(label="Folder", xalign=0))
        self.cwd_label = Gtk.Label(label=node.get("cwd") or "~", xalign=0, hexpand=True)
        self.cwd_label.set_ellipsize(3)
        self.cwd_label.set_max_width_chars(16)
        self.cwd_label.add_css_class("dim-label")
        folder.append(self.cwd_label)
        choose = Gtk.Button(label="Choose…")
        choose.connect("clicked", lambda *_a: builder.choose_folder(path))
        folder.append(choose)
        box.append(folder)

        # command row ---------------------------------------------------
        command = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=6)
        self.command_entry = Gtk.Entry()
        self.command_entry.set_placeholder_text("command to put in this terminal")
        self.command_entry.set_text(node.get("command") or "")
        self.command_entry.set_width_chars(8)
        self.command_entry.set_max_width_chars(28)
        self.command_entry.set_hexpand(True)
        self.command_entry.connect("changed", lambda entry: builder.set_field(
            path, "command", entry.get_text()))
        command.append(self.command_entry)

        snippets = Gtk.MenuButton(icon_name="view-list-symbolic")
        snippets.set_tooltip_text("Insert a snippet")
        snippets.set_popover(self._snippets_popover())
        command.append(snippets)

        keep = Gtk.Button(icon_name="list-add-symbolic")
        keep.set_tooltip_text("Save this command as a snippet")
        keep.add_css_class("flat")
        keep.connect("clicked", lambda *_a: builder.save_snippet(
            self.command_entry.get_text()))
        command.append(keep)
        box.append(command)

        self.set_child(box)

    def _snippets_popover(self) -> Gtk.Popover:
        popover = Gtk.Popover()
        inner = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
        inner.add_css_class("menu")
        snippets = self.builder.config.snippets
        if not snippets:
            label = Gtk.Label(label="No snippets yet — press ＋ on a command to add one")
            label.add_css_class("dim-label")
            label.set_margin_top(10)
            label.set_margin_bottom(10)
            label.set_margin_start(12)
            label.set_margin_end(12)
            inner.append(label)
        for snippet in snippets:
            button = Gtk.Button()
            button.add_css_class("flat")
            content = Gtk.Box(spacing=10)
            content.append(Gtk.Image(icon_name="utilities-terminal-symbolic"))
            column = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=0)
            name = Gtk.Label(label=snippet.get("name") or snippet.get("command", ""), xalign=0)
            cmd = Gtk.Label(label=snippet.get("command", ""), xalign=0)
            cmd.add_css_class("dim-label")
            cmd.add_css_class("caption")
            column.append(name)
            column.append(cmd)
            content.append(column)
            button.set_child(content)
            button.connect("clicked", lambda _b, text=snippet.get("command", ""),
                           p=popover: (self.command_entry.set_text(text), p.popdown()))
            inner.append(button)
        popover.set_child(inner)
        return popover


class SplitEditor(Gtk.Box):
    """A split node: orientation toggle, ratio readout and the two children."""

    def __init__(self, builder: "LayoutBuilder", tab_index: int, path: tuple, node: dict):
        super().__init__(orientation=Gtk.Orientation.VERTICAL, spacing=4)
        self.builder = builder
        self.node = node
        self.add_css_class("grove-split-editor")

        bar = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=6)
        self.ratio_label = Gtk.Label(label=f"ratio {node.get('ratio', 0.5):.2f}")
        self.ratio_label.add_css_class("dim-label")
        self.ratio_label.add_css_class("caption")

        flip = Gtk.Button(icon_name="object-rotate-right-symbolic")
        flip.set_tooltip_text("Flip the split direction")
        flip.add_css_class("flat")
        flip.connect("clicked", lambda *_a: builder.flip(path))
        bar.append(flip)

        close = Gtk.Button(icon_name="window-close-symbolic")
        close.set_tooltip_text("Merge this split back into one pane")
        close.add_css_class("flat")
        close.connect("clicked", lambda *_a: builder.merge(path))
        bar.append(close)

        spacer = Gtk.Box()
        spacer.set_hexpand(True)
        bar.append(spacer)
        bar.append(self.ratio_label)
        self.append(bar)

        horizontal = node.get("orientation", "h") == "h"
        paned = Gtk.Paned(orientation=Gtk.Orientation.HORIZONTAL if horizontal
                          else Gtk.Orientation.VERTICAL)
        paned.set_vexpand(True)
        paned.set_wide_handle(True)
        left = builder.build_node(tab_index, path + ("a",), node["a"])
        right = builder.build_node(tab_index, path + ("b",), node["b"])
        paned.set_start_child(left)
        paned.set_end_child(right)
        self.paned = paned
        self.append(paned)

        ratio = float(node.get("ratio", 0.5))
        self._placing = True

        def place():
            size = (paned.get_width() if horizontal else paned.get_height())
            if size <= 0:
                return GLib.SOURCE_CONTINUE
            self._placing = True
            paned.set_position(int(size * ratio))
            self._placing = False
            return GLib.SOURCE_REMOVE

        GLib.timeout_add(60, place)

        def dragged(_paned, _param):
            if self._placing:
                return
            size = (paned.get_width() if horizontal else paned.get_height())
            if size <= 0:
                return
            value = max(0.1, min(0.9, paned.get_position() / size))
            self.node["ratio"] = round(value, 3)
            self.ratio_label.set_text(f"ratio {value:.2f}")
            builder.touch(rebuild=False)

        paned.connect("notify::position", dragged)


class LayoutBuilder(Gtk.Box):
    """Tabs on the left, the pane tree of the selected tab on the right."""

    def __init__(self, config, document: dict, on_change=None):
        super().__init__(orientation=Gtk.Orientation.HORIZONTAL, spacing=0)
        self.config = config
        self.document = document
        self.on_change = on_change
        self.tab_index = 0
        self._refreshing = False
        self.hexpand = True
        self.vexpand = True

        # tab list -------------------------------------------------------
        side = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=0)
        side.set_size_request(190, -1)
        side.set_hexpand(False)
        side.set_valign(Gtk.Align.FILL)
        side.add_css_class("grove-layout-tabs")

        self.tab_list = Gtk.ListBox()
        self.tab_list.set_selection_mode(Gtk.SelectionMode.SINGLE)
        self.tab_list.add_css_class("navigation-sidebar")
        self.tab_list.connect("row-selected", self._tab_selected)
        scroller = Gtk.ScrolledWindow()
        scroller.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        scroller.set_propagate_natural_width(False)
        scroller.set_hexpand(False)
        scroller.set_child(self.tab_list)
        scroller.set_vexpand(True)
        side.append(scroller)

        buttons = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=6)
        buttons.set_margin_top(6)
        buttons.set_margin_bottom(8)
        buttons.set_margin_start(8)
        buttons.set_margin_end(8)
        add_tab = Gtk.Button(icon_name="list-add-symbolic")
        add_tab.set_tooltip_text("Add a tab")
        add_tab.add_css_class("flat")
        add_tab.connect("clicked", lambda *_a: self.add_tab())
        buttons.append(add_tab)
        remove_tab = Gtk.Button(icon_name="user-trash-symbolic")
        remove_tab.set_tooltip_text("Remove this tab")
        remove_tab.add_css_class("flat")
        remove_tab.connect("clicked", lambda *_a: self.remove_tab())
        buttons.append(remove_tab)
        spacer = Gtk.Box()
        spacer.set_hexpand(True)
        buttons.append(spacer)
        add_pane = Gtk.Button(label="Add Pane")
        add_pane.add_css_class("pill")
        add_pane.set_tooltip_text("Add a pane next to the first one")
        add_pane.connect("clicked", lambda *_a: self.add_pane_to_tab())
        buttons.append(add_pane)
        side.append(buttons)
        self.append(side)

        # pane tree ------------------------------------------------------
        self.canvas = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
        self.canvas.set_margin_top(10)
        self.canvas.set_margin_bottom(10)
        self.canvas.set_margin_start(10)
        self.canvas.set_margin_end(10)
        canvas_scroller = Gtk.ScrolledWindow()
        canvas_scroller.set_policy(Gtk.PolicyType.AUTOMATIC, Gtk.PolicyType.AUTOMATIC)
        canvas_scroller.set_child(self.canvas)
        canvas_scroller.set_hexpand(True)
        canvas_scroller.set_vexpand(True)
        self.append(canvas_scroller)

        self.refresh(select_tab=self.tab_index)

    # -- bookkeeping -----------------------------------------------------
    def touch(self, rebuild: bool = True):
        if rebuild:
            self.refresh(select_tab=self.tab_index)
        if self.on_change is not None:
            self.on_change(self.document)

    def _tab_selected(self, _list, row):
        if row is None or self._refreshing:
            return
        self.tab_index = row.index
        self.refresh(select_tab=self.tab_index)

    def refresh(self, select_tab: int | None = None):
        # selecting a row during a rebuild must not start another rebuild
        self._refreshing = True
        try:
            self._refresh_tabs(select_tab)
        finally:
            self._refreshing = False
        self._rebuild_canvas()

    def _refresh_tabs(self, select_tab: int | None = None):
        while (child := self.tab_list.get_first_child()) is not None:
            self.tab_list.remove(child)
        for index, tab in enumerate(self.document["tabs"]):
            row = Gtk.ListBoxRow()
            row.index = index
            label = Gtk.Label(label=tab.get("title") or f"tab {index + 1}", xalign=0)
            label.set_ellipsize(3)
            label.set_max_width_chars(16)
            label.set_margin_top(8)
            label.set_margin_bottom(8)
            label.set_margin_start(10)
            label.set_margin_end(10)
            row.set_child(label)
            self.tab_list.append(row)
        if self.document["tabs"]:
            self.tab_index = max(0, min(self.tab_index, len(self.document["tabs"]) - 1))
            row = self.tab_list.get_row_at_index(self.tab_index)
            if row is not None:
                self.tab_list.select_row(row)

    def _rebuild_canvas(self):
        while (child := self.canvas.get_first_child()) is not None:
            self.canvas.remove(child)
        if not self.document["tabs"]:
            empty = Gtk.Label(label="No tabs yet — press ＋")
            empty.add_css_class("dim-label")
            self.canvas.append(empty)
            return
        tab = self.document["tabs"][self.tab_index]

        header = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        header.append(Gtk.Label(label="Tab title", xalign=0))
        title = Gtk.Entry()
        title.set_text(tab.get("title") or "")
        title.set_hexpand(True)
        title.connect("changed", lambda entry: self.set_tab_title(entry.get_text()))
        header.append(title)
        self.canvas.append(header)

        self.canvas.append(self.build_node(self.tab_index, (), tab["layout"]))

    # -- node widgets ----------------------------------------------------
    def build_node(self, tab_index: int, path: tuple, node: dict) -> Gtk.Widget:
        if node.get("type") == "split":
            return SplitEditor(self, tab_index, path, node)
        return PaneCard(self, tab_index, path, node, self._number_of(path))

    def _number_of(self, path: tuple) -> int:
        return len([step for step in path if step]) + 1

    # -- mutations -------------------------------------------------------
    def add_tab(self):
        self.document["tabs"].append({"title": f"tab {len(self.document['tabs']) + 1}",
                                      "layout": new_terminal()})
        self.tab_index = len(self.document["tabs"]) - 1
        self.touch()

    def remove_tab(self):
        if len(self.document["tabs"]) <= 1:
            return
        self.document["tabs"].pop(self.tab_index)
        self.tab_index = max(0, self.tab_index - 1)
        self.touch()

    def set_tab_title(self, title: str):
        if self.document["tabs"]:
            self.document["tabs"][self.tab_index]["title"] = title
            self.touch(rebuild=False)

    def split(self, path: tuple, orientation: str):
        node = resolve(self.document, self.tab_index, path)
        if node is None:
            return
        if node.get("type") == "split":
            # a split is not a pane: add the new pane next to its last terminal
            path = self._last_terminal_path(path)
            node = resolve(self.document, self.tab_index, path)
        replacement = {
            "type": "split",
            "orientation": orientation,
            "ratio": 0.5,
            "a": copy.deepcopy(node),
            "b": new_terminal(node.get("cwd") or "~"),
        }
        self._replace(path, replacement)
        self.touch()

    def add_pane_to_tab(self):
        root = self.document["tabs"][self.tab_index]["layout"]
        self.split((), root.get("orientation", "h") if root.get("type") == "split" else "h")

    def _last_terminal_path(self, start: tuple = ()) -> tuple:
        node = resolve(self.document, self.tab_index, start)
        path = start
        while node is not None and node.get("type") == "split":
            path = path + ("b",)
            node = node.get("b")
        return path

    def remove(self, path: tuple):
        if not path:
            # the tab has a single pane: give it a fresh one instead of nothing
            self.document["tabs"][self.tab_index]["layout"] = new_terminal()
            self.touch()
            return
        parent, key = resolve_root_walk(self.document, self.tab_index, path)
        sibling_key = "b" if key == "a" else "a"
        sibling = parent.get(sibling_key)
        self._replace(path[:-1], copy.deepcopy(sibling))
        self.touch()

    def merge(self, path: tuple):
        node = resolve(self.document, self.tab_index, path)
        if node is None or node.get("type") != "split":
            return
        self._replace(path, copy.deepcopy(node["a"]))
        self.touch()

    def flip(self, path: tuple):
        node = resolve(self.document, self.tab_index, path)
        if node is None or node.get("type") != "split":
            return
        node["orientation"] = "v" if node.get("orientation", "h") == "h" else "h"
        self.touch()

    def _replace(self, path: tuple, replacement: dict):
        if not path:
            self.document["tabs"][self.tab_index]["layout"] = replacement
            return
        parent, key = resolve_root_walk(self.document, self.tab_index, path)
        parent[key] = replacement

    def set_field(self, path: tuple, key: str, value):
        node = resolve(self.document, self.tab_index, path)
        if node is None:
            return
        node[key] = value
        self.touch(rebuild=False)

    def choose_folder(self, path: tuple):
        dialog = Gtk.FileDialog(title="Folder for this terminal")
        dialog.select_folder(self.get_root(), None, self._folder_chosen, path)

    def _folder_chosen(self, dialog, result, path):
        try:
            folder = dialog.select_folder_finish(result)
        except GLib.Error:
            return
        if folder is None:
            return
        node = resolve(self.document, self.tab_index, path)
        if node is None:
            return
        node["cwd"] = folder.get_path()
        self.touch()

    def save_snippet(self, command: str):
        command = (command or "").strip()
        if not command:
            return
        dialog = Adw.AlertDialog(heading="Save snippet",
                                 body="A name for this command, so you can insert it "
                                      "in other layouts.")
        entry = Gtk.Entry(placeholder_text=command.split()[0])
        entry.set_margin_top(6)
        dialog.set_extra_child(entry)
        dialog.add_response("cancel", "Cancel")
        dialog.add_response("save", "Save")
        dialog.set_response_appearance("save", Adw.ResponseAppearance.SUGGESTED)
        dialog.set_default_response("save")

        def respond(_dialog, response):
            if response != "save":
                return
            name = entry.get_text().strip() or command.split()[0]
            self.config.add_snippet(name, command)
            self.touch()

        dialog.connect("response", respond)
        dialog.present(self.get_root())
