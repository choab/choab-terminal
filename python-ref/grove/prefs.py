"""Preferences: every knob lives in the dialog *and* in config.json."""

from __future__ import annotations

from gi.repository import Adw, Gtk, Pango

from .config import Config, CONFIG_FILE
from .themes import ORDER as THEME_ORDER, names as theme_names

CURSORS = ["Block", "Beam", "Underline"]
CURSOR_VALUES = ["block", "ibeam", "underline"]


class Preferences(Adw.PreferencesDialog):
    def __init__(self, config: Config, on_apply):
        super().__init__()
        self.config = config
        self.on_apply = on_apply
        self.set_title("Preferences")

        self.add(self._appearance())
        self.add(self._shell())
        self.add(self._layout())

    # -- helpers ---------------------------------------------------------
    def _combo(self, title: str, subtitle: str, labels: list[str], values: list[str], key):
        row = Adw.ComboRow(title=title, subtitle=subtitle)
        row.set_model(Gtk.StringList.new(labels))
        current = str(self.config.get(key))
        row.set_selected(values.index(current) if current in values else 0)
        row.connect("notify::selected",
                    lambda r, _p: self._set(key, values[r.get_selected()]))
        return row

    def _switch(self, title: str, subtitle: str, key):
        row = Adw.SwitchRow(title=title, subtitle=subtitle)
        row.set_active(bool(self.config.get(key)))
        row.connect("notify::active", lambda r, _p: self._set(key, r.get_active()))
        return row

    def _spin(self, title: str, subtitle: str, key, low, high, step, digits=0):
        adjustment = Gtk.Adjustment(value=float(self.config.get(key) or 0), lower=low,
                                    upper=high, step_increment=step,
                                    page_increment=step * 10, page_size=0)
        row = Adw.SpinRow(title=title, subtitle=subtitle, adjustment=adjustment,
                          climb_rate=0.25, digits=digits)
        row.connect("notify::value",
                    lambda r, _p: self._set(key, round(r.get_value(), digits)))
        return row

    def _percent_spin(self, title: str, subtitle: str, key, low, high, step):
        """A 0..100 spin row for a setting stored as a 0..1 fraction."""
        current = float(self.config.get(key) or 0.667) * 100
        adjustment = Gtk.Adjustment(value=current, lower=low, upper=high,
                                    step_increment=step, page_increment=step * 2,
                                    page_size=0)
        row = Adw.SpinRow(title=title, subtitle=subtitle, adjustment=adjustment,
                          climb_rate=0.25, digits=0)
        row.connect("notify::value",
                    lambda r, _p: self._set(key, round(r.get_value() / 100.0, 3)))
        return row

    def _entry(self, title: str, subtitle: str, key, placeholder=""):
        row = Adw.EntryRow(title=title)
        row.set_text(str(self.config.get(key) or ""))
        if placeholder:
            row.set_show_apply_button(False)
        row.connect("changed", lambda r: self._set(key, r.get_text(), save=False))
        row.connect("apply", lambda r: self._set(key, r.get_text()))
        row.connect("entry-activated", lambda r: self._set(key, r.get_text()))
        row.set_tooltip_text(subtitle)
        return row

    def _set(self, key, value, save=True):
        if key == "theme":
            # remember that this was a deliberate choice, so migrations never
            # second-guess the theme again
            self.config.set("theme-chosen", True, save=False)
        self.config.set(key, value, save=save)
        self.on_apply(key)

    # -- pages -----------------------------------------------------------
    def _appearance(self) -> Adw.PreferencesPage:
        page = Adw.PreferencesPage(title="Appearance", icon_name="applications-graphics-symbolic")
        group = Adw.PreferencesGroup(title="Terminal")
        page.add(group)
        group.add(self._combo("Theme",
                              "Drives the window background, the tabs and the terminal",
                              theme_names(), list(THEME_ORDER), "theme"))

        font_row = Adw.ActionRow(title="Font",
                                 subtitle="Monospace font and size used by every terminal")
        button = Gtk.FontDialogButton()
        button.set_valign(Gtk.Align.CENTER)
        button.set_use_font(True)
        button.set_font_desc(Pango.FontDescription.from_string(str(self.config.get("font"))))
        button.connect("notify::font-desc", self._font_changed)
        font_row.add_suffix(button)
        group.add(font_row)

        group.add(self._spin("Font scale", "Zoom kept across restarts", "font-scale",
                             0.5, 3.0, 0.05, digits=2))
        group.add(self._combo("Cursor", "Shape of the text cursor",
                              CURSORS, CURSOR_VALUES, "cursor-shape"))
        group.add(self._switch("Blinking cursor", "Blink the cursor when idle",
                               "cursor-blink"))
        group.add(self._spin("Padding", "Space around the text, in pixels", "padding",
                             0, 40, 2))
        group.add(self._spin("Window opacity", "0.5 – 1.0, needs a compositor", "opacity",
                             0.5, 1.0, 0.02, digits=2))
        group.add(self._switch("Visual bell", "Flash the pane instead of beeping",
                               "bell"))
        return page

    def _font_changed(self, button, _param):
        desc = button.get_font_desc()
        if desc is None:
            return
        self._set("font", desc.to_string())

    def _shell(self) -> Adw.PreferencesPage:
        page = Adw.PreferencesPage(title="Shell", icon_name="utilities-terminal-symbolic")
        group = Adw.PreferencesGroup(
            title="What runs in a new terminal",
            description=f"Empty fields fall back to $SHELL and your home folder. "
                        f"Settings file: {CONFIG_FILE}")
        page.add(group)
        group.add(self._entry("Shell", "Absolute path, e.g. /bin/bash or /usr/bin/fish",
                              "shell"))
        group.add(self._entry("Starting folder", "~ and $VARS are expanded", "start-dir"))
        group.add(self._spin("Scrollback", "Lines kept in each terminal's history",
                             "scrollback", 1000, 500000, 1000))

        behaviour = Adw.PreferencesGroup(title="Behaviour")
        page.add(behaviour)
        behaviour.add(self._switch(
            "Keep the pane after a command ends",
            "Saved workspace commands leave you at a shell instead of closing the pane",
            "keep-open"))
        behaviour.add(self._switch(
            "Close the pane when its shell exits",
            "Typing exit closes that pane, the tab when it was the last one, and "
            "the window when it was the last tab",
            "close-on-exit"))
        behaviour.add(self._switch(
            "Ask before closing a busy tab",
            "Confirm when a command is still running in the foreground",
            "confirm-close"))
        return page

    def _layout(self) -> Adw.PreferencesPage:
        page = Adw.PreferencesPage(title="Layout", icon_name="preferences-desktop-symbolic")
        group = Adw.PreferencesGroup(title="Sidebar")
        page.add(group)
        group.add(self._switch("Show the sidebar", "Folder browser and workspaces",
                               "show-sidebar"))
        group.add(self._spin("Sidebar width", "In pixels; drag the divider to change it",
                             "sidebar-width", 120, 520, 10))
        group.add(self._switch("Show hidden folders", "Dotfolders in the browser",
                               "show-hidden"))

        session = Adw.PreferencesGroup(
            title="Workspaces and session",
            description="Workspaces are saved with their tabs, panes, folders and commands.")
        page.add(session)
        session.add(self._switch("Restore the last session on start",
                                 "Reopen the tabs and panes you had when Grove closed",
                                 "restore-session"))
        return page
