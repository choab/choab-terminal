"""Panes: a tab holds a tree of panes, split with Gtk.Paned.

Each pane is a thin Gtk.Box that owns one Terminal, so splitting moves the
box rather than the VTE widget itself (VTE does not like being unparented),
and so a pane can carry its own styling — border, focus ring, future title bar.
"""

from __future__ import annotations

from gi.repository import GLib, Gtk

from .terminal import Terminal


class Pane(Gtk.Box):
    """A frame around one terminal."""

    def __init__(self, terminal: Terminal):
        super().__init__(orientation=Gtk.Orientation.VERTICAL, spacing=0)
        self.terminal = terminal
        self.add_css_class("grove-pane")
        self.set_hexpand(True)
        self.set_vexpand(True)
        self.append(terminal)

    def to_layout(self) -> dict:
        return self.terminal.to_layout()


def _walk_panes(widget):
    if widget is None:
        return
    if isinstance(widget, Gtk.Paned):
        yield from _walk_panes(widget.get_start_child())
        yield from _walk_panes(widget.get_end_child())
    elif isinstance(widget, Pane):
        yield widget


def serialize_tree(widget):
    if widget is None:
        return None
    if isinstance(widget, Gtk.Paned):
        horizontal = widget.get_orientation() == Gtk.Orientation.HORIZONTAL
        size = widget.get_width() if horizontal else widget.get_height()
        ratio = (widget.get_position() / size) if size else 0.5
        return {
            "type": "split",
            "orientation": "h" if horizontal else "v",
            "ratio": max(0.1, min(0.9, ratio)),
            "a": serialize_tree(widget.get_start_child()),
            "b": serialize_tree(widget.get_end_child()),
        }
    return widget.to_layout()


def build_tree(layout, make_terminal):
    """Rebuild a pane tree; make_terminal(layout) -> Terminal."""
    if not isinstance(layout, dict):
        return None
    if layout.get("type") == "split":
        orientation = (Gtk.Orientation.HORIZONTAL if layout.get("orientation", "h") == "h"
                       else Gtk.Orientation.VERTICAL)
        start = build_tree(layout.get("a"), make_terminal)
        end = build_tree(layout.get("b"), make_terminal)
        if start is None or end is None:
            return start or end
        paned = Gtk.Paned(orientation=orientation)
        _style_paned(paned)
        paned.set_start_child(start)
        paned.set_end_child(end)
        ratio = float(layout.get("ratio") or 0.5)

        def place(paned=paned, ratio=ratio):
            size = paned.get_width() if paned.get_orientation() == Gtk.Orientation.HORIZONTAL \
                else paned.get_height()
            if size <= 0:
                return GLib.SOURCE_CONTINUE
            paned.set_position(int(size * ratio))
            return GLib.SOURCE_REMOVE

        GLib.timeout_add(50, place)
        paned.connect("map", lambda p, r=ratio: GLib.idle_add(place, p, r) and False)
        return paned
    return Pane(make_terminal(layout))


def _style_paned(paned: Gtk.Paned):
    paned.add_css_class("grove-paned")
    paned.set_wide_handle(False)
    paned.set_resize_start_child(True)
    paned.set_resize_end_child(True)
    paned.set_shrink_start_child(False)
    paned.set_shrink_end_child(False)


class PaneGroup(Gtk.Box):
    """Holds the panes of one tab: a plain box with a single child, so moving
    panes around never goes through a container that caches its child."""

    def __init__(self):
        super().__init__(orientation=Gtk.Orientation.VERTICAL)
        self.last_focused: Terminal | None = None
        # set by the Window to relabel the tab as "<tab> | <terminal id>"
        self.on_pane_focus = None

    # Adw.Bin-like helpers over a one-child box
    def get_child(self):
        return self.get_first_child()

    def set_child(self, widget):
        old = self.get_first_child()
        if old is widget:
            return
        if old is not None:
            self.remove(old)
        if widget is not None:
            self.append(widget)

    # -- structure -------------------------------------------------------
    def attach_first(self, terminal: Terminal):
        self.set_child(Pane(terminal))
        self.last_focused = terminal
        self._watch_focus(terminal)

    def adopt(self):
        """Take over an already built pane tree (session/workspace restore)."""
        for terminal in self.terminals():
            self._watch_focus(terminal)
        terms = self.terminals()
        self.last_focused = terms[0] if terms else None

    def attach_split(self, terminal: Terminal, orientation: Gtk.Orientation,
                     new_terminal: Terminal):
        pane = self._pane_of(terminal)
        if pane is None:
            self.attach_first(new_terminal)
            return None

        parent = pane.get_parent()
        slot = None
        if isinstance(parent, Gtk.Paned):
            slot = "start" if parent.get_start_child() is pane else "end"
            # ask the paned to let go of it; unparent() alone leaves the paned
            # pointing at a widget it no longer owns
            if slot == "start":
                parent.set_start_child(None)
            else:
                parent.set_end_child(None)
        elif parent is self:
            self.set_child(None)
        else:
            pane.unparent()

        paned = Gtk.Paned(orientation=orientation)
        _style_paned(paned)
        paned.set_start_child(pane)
        paned.set_end_child(Pane(new_terminal))
        self._watch_focus(new_terminal)

        if parent is self:
            self.set_child(paned)
        elif isinstance(parent, Gtk.Paned):
            if slot == "start":
                parent.set_start_child(paned)
            else:
                parent.set_end_child(paned)
        else:
            self.set_child(paned)

        self.last_focused = new_terminal
        new_terminal.grab_focus()
        return paned

    def close_terminal(self, terminal: Terminal) -> bool:
        """Remove a terminal; returns True when the group is empty."""
        pane = self._pane_of(terminal)
        if pane is None:
            return not self.terminals()
        # hand focus over before detaching, so the paned is never left holding
        # focus for a widget that is on its way out
        others = [t for t in self.terminals() if t is not terminal]
        if others:
            # always hand focus over first: the paned must never keep a focus
            # child that is being removed (GTK warns, and focus is lost)
            others[0].grab_focus()
        parent = pane.get_parent()
        if isinstance(parent, Gtk.Paned):
            if parent.get_start_child() is pane:
                parent.set_start_child(None)
            else:
                parent.set_end_child(None)
        elif parent is self:
            self.set_child(None)
        else:
            pane.unparent()

        if not isinstance(parent, Gtk.Paned):
            return True

        if parent.get_start_child() is not None:
            sibling = parent.get_start_child()
            parent.set_start_child(None)
        else:
            sibling = parent.get_end_child()
            parent.set_end_child(None)
        grand = parent.get_parent()

        if grand is None:
            self.set_child(sibling)
        elif isinstance(grand, Gtk.Paned):
            if grand.get_start_child() is parent:
                grand.set_start_child(sibling)
            else:
                grand.set_end_child(sibling)
        else:
            self.set_child(sibling)

        remaining = self.terminals()
        if not remaining:
            return True
        if terminal is self.last_focused:
            self.last_focused = remaining[0]
            self.last_focused.grab_focus()
        return False

    def _pane_of(self, terminal: Terminal) -> Pane | None:
        for pane in _walk_panes(self.get_child()):
            if pane.terminal is terminal:
                return pane
        return None

    def _watch_focus(self, terminal: Terminal):
        focus = Gtk.EventControllerFocus()

        def _focused(*_a, t=terminal):
            self.last_focused = t
            if self.on_pane_focus:
                self.on_pane_focus(t)

        focus.connect("enter", _focused)
        terminal.add_controller(focus)

    # -- queries ---------------------------------------------------------
    def terminals(self) -> list[Terminal]:
        return [pane.terminal for pane in _walk_panes(self.get_child())]

    def focused_terminal(self) -> Terminal | None:
        terms = self.terminals()
        if not terms:
            return None
        root = self.get_root()
        widget = root.get_focus() if root else None
        while widget is not None:
            if isinstance(widget, Terminal) and widget in terms:
                return widget
            widget = widget.get_parent()
        focused = self.last_focused
        return focused if focused in terms else terms[0]

    def focus_step(self, delta: int = 1):
        terms = self.terminals()
        if not terms:
            return
        current = self.focused_terminal()
        index = terms.index(current) if current in terms else 0
        terms[(index + delta) % len(terms)].grab_focus()

    def title(self) -> str:
        terminal = self.focused_terminal()
        return terminal.get_tab_title() if terminal else ""

    def cwd(self) -> str:
        terminal = self.focused_terminal()
        return terminal.get_cwd() if terminal else ""

    def serialize(self) -> dict:
        return serialize_tree(self.get_child())
