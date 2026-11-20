"""The layout editor: a JSON document you can read, fix and apply.

Buttons: Open (file), Save As, Format, Help, and Apply with a mode selector
(Run commands / Type only / Skip commands). Validation problems are shown in a
banner instead of a traceback, and Apply is refused until the document is
valid.
"""

from __future__ import annotations

import json

from gi.repository import Adw, Gio, GLib, Gtk

from . import layouts

MODES = [
    ("Run commands now", "run"),
    ("Type commands, don't run", "type"),
    ("Ignore commands", "skip"),
]


class LayoutEditor(Adw.Window):
    def __init__(self, parent, document: dict | None = None, on_apply=None):
        super().__init__(transient_for=parent, modal=True)
        self.set_title("Layout")
        self.set_default_size(880, 640)
        self.set_size_request(520, 360)
        self.on_apply = on_apply
        self.path = None

        document = layouts.normalise(document) if document else layouts.normalise(
            {"name": "new-layout", "commands": "ask", "tabs": [{"title": "tab 1",
             "layout": {"type": "terminal", "cwd": "~", "command": ""}}]})
        self.document_name = document.get("name", "layout")

        toolbar = Adw.ToolbarView()
        header = Adw.HeaderBar()
        header.set_title_widget(Adw.WindowTitle(title=f"Layout — {self.document_name}"))

        open_button = Gtk.Button(icon_name="document-open-symbolic")
        open_button.set_tooltip_text("Open a layout file")
        open_button.connect("clicked", lambda *_a: self.open_file())
        header.pack_start(open_button)

        save_button = Gtk.Button(label="Save As…")
        save_button.connect("clicked", lambda *_a: self.save_file())
        header.pack_end(save_button)

        help_button = Gtk.MenuButton(icon_name="help-about-symbolic")
        help_button.set_tooltip_text("Layout format")
        help_popover = Gtk.Popover()
        help_label = Gtk.Label(label=layouts.HELP)
        help_label.add_css_class("monospace")
        help_label.set_xalign(0)
        help_label.set_wrap(True)
        help_label.set_margin_top(12)
        help_label.set_margin_bottom(12)
        help_label.set_margin_start(12)
        help_label.set_margin_end(12)
        help_label.set_max_width_chars(64)
        help_popover.set_child(help_label)
        help_button.set_popover(help_popover)
        header.pack_end(help_button)

        format_button = Gtk.Button(label="Format")
        format_button.connect("clicked", lambda *_a: self.format_text())
        header.pack_end(format_button)
        toolbar.add_top_bar(header)

        # text area -------------------------------------------------------
        self.banner = Adw.Banner(title="", revealed=False)
        banner_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
        banner_box.append(self.banner)

        self.buffer = Gtk.TextBuffer()
        self.buffer.set_text(layouts.pretty(document))
        self.buffer.connect("changed", lambda *_a: self.banner.set_revealed(False))
        self.view = Gtk.TextView(buffer=self.buffer)
        self.view.set_monospace(True)
        self.view.set_wrap_mode(Gtk.WrapMode.NONE)
        self.view.set_indent(2)
        self.view.set_left_margin(10)
        self.view.set_right_margin(10)
        self.view.set_top_margin(8)
        self.view.set_bottom_margin(8)
        self.view.add_css_class("grove-layout-editor")
        self.view.add_css_class("monospace")

        scroller = Gtk.ScrolledWindow()
        scroller.set_policy(Gtk.PolicyType.AUTOMATIC, Gtk.PolicyType.AUTOMATIC)
        scroller.set_child(self.view)
        scroller.set_vexpand(True)
        banner_box.append(scroller)
        toolbar.set_content(banner_box)

        # bottom bar: mode + apply ----------------------------------------
        bottom = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        bottom.set_margin_top(8)
        bottom.set_margin_bottom(8)
        bottom.set_margin_start(12)
        bottom.set_margin_end(12)

        self.mode_combo = Gtk.DropDown.new_from_strings([label for label, _ in MODES])
        self.mode_combo.set_tooltip_text("What to do with the written commands")
        bottom.append(Gtk.Label(label="On apply:"))
        bottom.append(self.mode_combo)

        spacer = Gtk.Box()
        spacer.set_hexpand(True)
        bottom.append(spacer)

        cancel = Gtk.Button(label="Cancel")
        cancel.connect("clicked", lambda *_a: self.close())
        bottom.append(cancel)

        self.apply_button = Gtk.Button(label="Apply Layout")
        self.apply_button.add_css_class("suggested-action")
        self.apply_button.connect("clicked", lambda *_a: self.apply())
        bottom.append(self.apply_button)

        bottom_bar = Adw.ToolbarView()
        bottom_bar.set_content(bottom)
        toolbar.add_bottom_bar(bottom_bar)

        self.set_content(toolbar)
        self.view.grab_focus()

    # -- text ------------------------------------------------------------
    def get_text(self) -> str:
        start, end = self.buffer.get_bounds()
        return self.buffer.get_text(start, end, True)

    def set_text(self, text: str):
        self.buffer.set_text(text)

    def format_text(self):
        try:
            document = layouts.normalise(json.loads(self.get_text()))
        except ValueError as exc:
            self.show_error(f"not valid JSON: {exc}")
            return
        self.set_text(layouts.pretty(document))
        self.banner.set_revealed(False)

    def show_error(self, message: str):
        self.banner.set_title(message)
        self.banner.set_revealed(True)

    # -- files -----------------------------------------------------------
    def open_file(self):
        dialog = Gtk.FileDialog(title="Open layout")
        folder = Gio.File.new_for_path(str(layouts.default_dir()))
        dialog.set_initial_folder(folder)
        dialog.open(self, None, self._opened)

    def _opened(self, dialog, result):
        try:
            file = dialog.open_finish(result)
        except GLib.Error:
            return
        if file is None:
            return
        try:
            text = file.load_contents(None)[1].decode("utf-8")
        except GLib.Error as exc:
            self.show_error(f"cannot read {file.get_basename()}: {exc.message}")
            return
        self.path = file.get_path()
        self.document_name = file.get_basename().removesuffix(".json")
        self.set_text(text)
        self.banner.set_revealed(False)

    def save_file(self):
        dialog = Gtk.FileDialog(title="Save layout")
        name = (self.document_name or "layout").replace(" ", "-")
        dialog.set_initial_name(f"{name}.json")
        dialog.set_initial_folder(Gio.File.new_for_path(str(layouts.default_dir())))
        dialog.save(self, None, self._saved)

    def _saved(self, dialog, result):
        try:
            file = dialog.save_finish(result)
        except GLib.Error:
            return
        if file is None:
            return
        try:
            document = layouts.normalise(json.loads(self.get_text()))
        except ValueError as exc:
            self.show_error(f"not valid JSON: {exc}")
            return
        try:
            file.replace_contents(layouts.pretty(document).encode("utf-8"), None,
                                  False, Gio.FileCreateFlags.REPLACE_DESTINATION, None)
        except GLib.Error as exc:
            self.show_error(f"cannot write: {exc.message}")
            return
        self.path = file.get_path()
        self.banner.set_revealed(False)

    # -- apply -----------------------------------------------------------
    def selected_mode(self) -> str:
        index = self.mode_combo.get_selected()
        return MODES[max(0, min(len(MODES) - 1, index))][1]

    def apply(self):
        try:
            raw = json.loads(self.get_text())
        except ValueError as exc:
            self.show_error(f"not valid JSON: {exc}")
            return
        problems = layouts.validate(raw)
        if problems:
            self.show_error(problems[0] + (f"  (+{len(problems) - 1} more)"
                                           if len(problems) > 1 else ""))
            return
        document = layouts.normalise(raw)
        if self.on_apply is not None:
            self.on_apply(document, self.selected_mode())
        self.close()
