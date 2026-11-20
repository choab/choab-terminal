"""Themes: one palette drives the window chrome, the tabs and the terminals.

Each theme carries a background, a foreground, a 16 colour ANSI palette and the
few derived colours the window chrome needs (header, sidebar, borders, muted
text, accent). `system` follows the desktop for the chrome and keeps the
Adwaita terminal palette.
"""

from __future__ import annotations

from dataclasses import dataclass


@dataclass(frozen=True)
class Theme:
    id: str
    name: str
    kind: str                     # dark | light | auto
    bg: str = ""
    fg: str = ""
    header: str = ""
    sidebar: str = ""
    border: str = ""
    muted: str = ""
    accent: str = ""
    term_bg: str = ""
    term_fg: str = ""
    palette: tuple = ()

    @property
    def custom(self) -> bool:
        return bool(self.bg)


def _rgb(value: str):
    value = value.lstrip("#")
    return tuple(int(value[i:i + 2], 16) for i in (0, 2, 4))


def mix(a: str, b: str, t: float) -> str:
    ca, cb = _rgb(a), _rgb(b)
    return "#%02x%02x%02x" % tuple(
        max(0, min(255, round(ca[i] + (cb[i] - ca[i]) * t))) for i in range(3))


def _mk(theme_id: str, name: str, kind: str, bg: str, fg: str, palette: list,
        accent: str = "") -> Theme:
    dark = kind == "dark"
    return Theme(
        id=theme_id,
        name=name,
        kind=kind,
        bg=bg,
        fg=fg,
        header=mix(bg, fg, 0.06 if dark else 0.05),
        sidebar=mix(bg, fg, 0.035 if dark else 0.025),
        border=mix(bg, fg, 0.24 if dark else 0.20),
        muted=mix(fg, bg, 0.38 if dark else 0.35),
        accent=accent or palette[4],
        term_bg=bg,
        term_fg=fg,
        palette=tuple(palette),
    )


# -- the catalogue -------------------------------------------------------
_DARK = [
    _mk("dracula", "Dracula", "dark", "#282a36", "#f8f8f2", [
        "#21222c", "#ff5555", "#50fa7b", "#f1fa8c", "#bd93f9", "#ff79c6",
        "#8be9fd", "#f8f8f2", "#6272a4", "#ff6e6e", "#69ff94", "#ffffa5",
        "#d6acff", "#ff92df", "#a4ffff", "#ffffff"]),
    _mk("nord", "Nord", "dark", "#2e3440", "#d8dee9", [
        "#3b4252", "#bf616a", "#a3be8c", "#ebcb8b", "#81a1c1", "#b48ead",
        "#88c0d0", "#e5e9f0", "#4c566a", "#bf616a", "#a3be8c", "#ebcb8b",
        "#81a1c1", "#b48ead", "#8fbcbb", "#eceff4"]),
    _mk("gruvbox-dark", "Gruvbox Dark", "dark", "#282828", "#ebdbb2", [
        "#282828", "#cc241d", "#98971a", "#d79921", "#458588", "#b16286",
        "#689d6a", "#a89984", "#928374", "#fb4934", "#b8bb26", "#fabd2f",
        "#83a598", "#d3869b", "#8ec07c", "#ebdbb2"]),
    _mk("solarized-dark", "Solarized Dark", "dark", "#002b36", "#839496", [
        "#073642", "#dc322f", "#859900", "#b58900", "#268bd2", "#d33682",
        "#2aa198", "#eee8d5", "#002b36", "#cb4b16", "#586e75", "#657b83",
        "#839496", "#6c71c4", "#93a1a1", "#fdf6e3"]),
    _mk("one-dark", "One Dark", "dark", "#282c34", "#abb2bf", [
        "#1e2127", "#e06c75", "#98c379", "#d19a66", "#61afef", "#c678dd",
        "#56b6c2", "#abb2bf", "#5c6370", "#e06c75", "#98c379", "#d19a66",
        "#61afef", "#c678dd", "#56b6c2", "#ffffff"]),
    _mk("monokai", "Monokai", "dark", "#272822", "#f8f8f2", [
        "#272822", "#f92672", "#a6e22e", "#f4bf75", "#66d9ef", "#ae81ff",
        "#a1efe4", "#f8f8f2", "#75715e", "#f92672", "#a6e22e", "#f4bf75",
        "#66d9ef", "#ae81ff", "#a1efe4", "#f9f8f5"]),
    _mk("tokyo-night", "Tokyo Night", "dark", "#1a1b26", "#c0caf5", [
        "#15161e", "#f7768e", "#9ece6a", "#e0af68", "#7aa2f7", "#bb9af7",
        "#7dcfff", "#a9b1d6", "#414868", "#f7768e", "#9ece6a", "#e0af68",
        "#7aa2f7", "#bb9af7", "#7dcfff", "#c0caf5"]),
    _mk("catppuccin-mocha", "Catppuccin Mocha", "dark", "#1e1e2e", "#cdd6f4", [
        "#45475a", "#f38ba8", "#a6e3a1", "#f9e2af", "#89b4fa", "#f5c2e7",
        "#94e2d5", "#bac2de", "#585b70", "#f38ba8", "#a6e3a1", "#f9e2af",
        "#89b4fa", "#f5c2e7", "#94e2d5", "#a6adc8"]),
    _mk("kanagawa", "Kanagawa", "dark", "#1f1f28", "#dcd7ba", [
        "#090618", "#c34043", "#76946a", "#c0a36e", "#7e9cd8", "#957fb8",
        "#6a9589", "#c8c093", "#727169", "#e82424", "#98bb6c", "#e6c384",
        "#7fb4ca", "#938aa9", "#7aa89f", "#dcd7ba"]),
    _mk("everforest-dark", "Everforest Dark", "dark", "#2d353b", "#d3c6aa", [
        "#475258", "#e67e80", "#a7c080", "#dbbc7f", "#7fbbb3", "#d699b6",
        "#83c092", "#d3c6aa", "#475258", "#e67e80", "#a7c080", "#dbbc7f",
        "#7fbbb3", "#d699b6", "#83c092", "#d3c6aa"]),
    _mk("rose-pine", "Rosé Pine", "dark", "#191724", "#e0def4", [
        "#26233a", "#eb6f92", "#31748f", "#f6c177", "#9ccfd8", "#c4a7e7",
        "#ebbcba", "#e0def4", "#6e6a86", "#eb6f92", "#31748f", "#f6c177",
        "#9ccfd8", "#c4a7e7", "#ebbcba", "#e0def4"]),
    _mk("github-dark", "GitHub Dark", "dark", "#0d1117", "#c9d1d9", [
        "#484f58", "#ff7b72", "#3fb950", "#d29922", "#58a6ff", "#bc8cff",
        "#39c5cf", "#b1bac4", "#6e7681", "#ffa198", "#56d364", "#e3b341",
        "#79c0ff", "#d2a8ff", "#56d4dd", "#f0f6fc"]),
]

_LIGHT = [
    _mk("solarized-light", "Solarized Light", "light", "#fdf6e3", "#657b83", [
        "#073642", "#dc322f", "#859900", "#b58900", "#268bd2", "#d33682",
        "#2aa198", "#eee8d5", "#002b36", "#cb4b16", "#586e75", "#657b83",
        "#839496", "#6c71c4", "#93a1a1", "#fdf6e3"]),
    _mk("gruvbox-light", "Gruvbox Light", "light", "#fbf1c7", "#3c3836", [
        "#fbf1c7", "#cc241d", "#98971a", "#d79921", "#458588", "#b16286",
        "#689d6a", "#7c6f64", "#928374", "#9d0006", "#79740e", "#b57614",
        "#076678", "#8f3f71", "#427b58", "#3c3836"]),
    _mk("catppuccin-latte", "Catppuccin Latte", "light", "#eff1f5", "#4c4f69", [
        "#5c5f77", "#d20f39", "#40a02b", "#df8e1d", "#1e66f5", "#ea76cb",
        "#179299", "#acb0be", "#6c6f85", "#d20f39", "#40a02b", "#df8e1d",
        "#1e66f5", "#ea76cb", "#179299", "#bcc0cc"]),
    _mk("one-light", "One Light", "light", "#fafafa", "#383a42", [
        "#383a42", "#e45649", "#50a14f", "#c18401", "#4078f2", "#a626a4",
        "#0184bc", "#a0a1a7", "#4f525e", "#e06c75", "#98c379", "#e5c07b",
        "#61afef", "#c678dd", "#56b6c2", "#ffffff"]),
    _mk("github-light", "GitHub Light", "light", "#ffffff", "#24292f", [
        "#24292f", "#cf222e", "#116329", "#4d2d00", "#0969da", "#8250df",
        "#1b7c83", "#6e7781", "#57606a", "#a40e26", "#1a7f37", "#633c01",
        "#218bff", "#a475f9", "#3192aa", "#8c959f"]),
    _mk("rose-pine-dawn", "Rosé Pine Dawn", "light", "#faf4ed", "#575279", [
        "#f2e9e1", "#b4637a", "#286983", "#ea9d34", "#56949f", "#907aa9",
        "#d7827e", "#575279", "#9893a5", "#b4637a", "#286983", "#ea9d34",
        "#56949f", "#907aa9", "#d7827e", "#575279"]),
    _mk("everforest-light", "Everforest Light", "light", "#f2efdf", "#5c6a72", [
        "#5c6a72", "#f85552", "#8da101", "#dfa000", "#3a94c5", "#df69ba",
        "#35a77c", "#939f91", "#a6b0a0", "#f85552", "#8da101", "#dfa000",
        "#3a94c5", "#df69ba", "#35a77c", "#5c6a72"]),
    _mk("papercolor-light", "PaperColor Light", "light", "#eeeeee", "#444444", [
        "#444444", "#af0000", "#008700", "#5f8700", "#0087af", "#878787",
        "#005f87", "#bcbcbc", "#444444", "#d70000", "#d70087", "#8700af",
        "#d75f00", "#d75f00", "#005faf", "#005f87"]),
]

SYSTEM = Theme(id="system", name="Follow desktop", kind="auto")

THEMES: dict[str, Theme] = {theme.id: theme for theme in [SYSTEM, *_DARK, *_LIGHT]}
ORDER: list[str] = [theme.id for theme in [SYSTEM, *_DARK, *_LIGHT]]
DARK_IDS = {theme.id for theme in _DARK}
LIGHT_IDS = {theme.id for theme in _LIGHT}


def get(theme_id: str | None) -> Theme:
    theme = THEMES.get(str(theme_id or ""))
    if theme is None:
        if theme_id:
            # a typo in config.json should not silently become Follow-desktop
            import sys
            print(f"grove: unknown theme {theme_id!r}, using system", file=sys.stderr)
        return SYSTEM
    return theme


def names() -> list[str]:
    """Combo-row labels, in catalogue order, with the kind appended."""
    labels = []
    for theme_id in ORDER:
        theme = THEMES[theme_id]
        if theme.kind == "auto":
            labels.append(theme.name)
        else:
            labels.append(f"{theme.name}  ·  {'dark' if theme.kind == 'dark' else 'light'}")
    return labels
