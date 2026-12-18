//! CSS: the static chrome stylesheet plus the per-theme colour layer.

use choab_core::themes::Theme;

pub const STYLE_CSS: &str = include_str!("../style.css");

/// The rules that carry a theme's colours into the window itself.
pub fn theme_css(theme: &Theme, header_style: &str) -> String {
    if !theme.custom() {
        return String::new();
    }
    let bg = &theme.bg;
    let fg = &theme.fg;
    let header = theme.header_color(header_style);
    let muted = &theme.muted;
    let border = &theme.border;
    let accent = &theme.accent;
    let term_bg = &theme.term_bg;
    let sidebar = &theme.sidebar;
    let header_border = if header_style == "flat" {
        "none".to_string()
    } else {
        format!("inset 0 -1px {border}")
    };

    format!(
        r#"
@define-color accent_bg_color {accent};
@define-color accent_color {accent};
@define-color window_bg_color {bg};
@define-color window_fg_color {fg};
@define-color view_bg_color {term_bg};
@define-color view_fg_color {fg};
@define-color headerbar_bg_color {header};
@define-color headerbar_fg_color {fg};
@define-color sidebar_bg_color {sidebar};
@define-color sidebar_fg_color {fg};
@define-color card_bg_color {header};
@define-color popover_bg_color {header};
@define-color dialog_bg_color {header};
@define-color borders {border};

window.grove-window {{
    background-color: {bg};
    color: {fg};
}}

headerbar,
headerbar > windowhandle,
headerbar > windowhandle > box {{
    background-color: {header};
    color: {fg};
    box-shadow: {header_border};
}}

.grove-sidebar headerbar,
.grove-sidebar headerbar > windowhandle,
.grove-sidebar headerbar > windowhandle > box {{
    background-color: {sidebar};
    box-shadow: inset 0 -1px alpha({border}, 0.65);
}}

headerbar .grove-icon-btn {{
    color: {muted};
}}

headerbar .grove-icon-btn:hover {{
    background-color: alpha({fg}, 0.08);
    color: {fg};
}}

headerbar .grove-icon-btn:checked,
headerbar .grove-icon-btn:active {{
    background-color: alpha({accent}, 0.18);
    color: {accent};
}}

.grove-segmented {{
    background-color: alpha({fg}, 0.05);
    border-radius: 8px;
    padding: 2px;
    box-shadow: inset 0 0 0 1px alpha({border}, 0.65);
}}

.grove-segmented > button {{
    min-width: 26px;
    min-height: 24px;
    padding: 0 6px;
    border-radius: 6px;
    color: {muted};
    background-color: transparent;
}}

.grove-segmented > button:hover {{
    color: {fg};
    background-color: alpha({fg}, 0.07);
}}

.grove-segmented > button:checked {{
    background-color: alpha({accent}, 0.22);
    color: {accent};
    box-shadow: inset 0 0 0 1px alpha({accent}, 0.35);
}}

.grove-tabstrip, .grove-tabscroll {{
    background-color: {header};
}}

.grove-tab {{ color: {muted}; }}
.grove-tab:hover {{
    background-color: alpha({fg}, 0.07);
    color: {fg};
}}

.grove-tab.active .grove-tab-dot {{
    background-color: {accent};
}}

.grove-tab-badge {{
    background-color: alpha({accent}, 0.22);
    color: {fg};
}}

.grove-tabstrip.tabs-chrome .grove-tab.active {{
    background-color: {term_bg};
    color: {fg};
    box-shadow: inset 0 0 0 1px {border};
}}
.grove-tabstrip.tabs-chrome .grove-tab.active:hover {{ background-color: {term_bg}; }}

.grove-tabstrip.tabs-underline .grove-tab {{ border-radius: 8px 8px 0 0; }}
.grove-tabstrip.tabs-underline .grove-tab.active {{
    background-color: alpha({fg}, 0.07);
    color: {fg};
    box-shadow: inset 0 -2px {accent};
}}

.grove-tabstrip.tabs-pill .grove-tab {{ border-radius: 999px; }}
.grove-tabstrip.tabs-pill .grove-tab.active {{
    background-color: alpha({accent}, 0.20);
    color: {fg};
    box-shadow: inset 0 0 0 1px alpha({accent}, 0.55);
}}
.grove-tabstrip.tabs-pill .grove-tab.active:hover {{ background-color: alpha({accent}, 0.26); }}

.grove-tabstrip.tabs-segmented .grove-tabs {{
    background-color: alpha({fg}, 0.06);
}}
.grove-tabstrip.tabs-segmented .grove-tab.active {{
    background-color: {term_bg};
    color: {fg};
    box-shadow: 0 1px 3px alpha(black, 0.28),
                inset 0 0 0 1px {border};
}}

.grove-pathbar, .grove-crumb, .grove-empty {{
    background-color: transparent;
    color: {muted};
}}

.grove-crumb:hover {{
    background-color: alpha({accent}, 0.14);
    color: {fg};
}}

.grove-crumb-current {{
    background-color: alpha({accent}, 0.18);
    color: {fg};
    box-shadow: inset 0 0 0 1px alpha({accent}, 0.32);
}}

.grove-filter-entry {{
    background-color: {header};
    color: {fg};
    box-shadow: inset 0 0 0 1px alpha({border}, 0.75);
}}

.grove-filter-entry:focus-within {{
    box-shadow: inset 0 0 0 1px {accent};
}}

.grove-open-here-btn {{
    background-color: alpha({accent}, 0.14);
    color: {fg};
    box-shadow: inset 0 0 0 1px alpha({accent}, 0.34);
}}
.grove-open-here-btn:hover {{
    background-color: alpha({accent}, 0.22);
    box-shadow: inset 0 0 0 1px alpha({accent}, 0.55);
}}

.grove-files, .grove-files listview, .grove-file,
.grove-workspaces, .grove-workspaces listview {{
    background-color: transparent;
    color: {fg};
}}

.grove-files row:hover {{
    background-color: alpha({fg}, 0.05);
}}

.grove-files row:selected {{
    background-color: alpha({accent}, 0.16);
}}

.grove-layouts row:selected {{
    background-color: alpha({accent}, 0.18);
    box-shadow: inset 3px 0 0 {accent};
}}

scrolledwindow, listview {{ background-color: transparent; }}

.grove-sidebar {{
    background-color: {sidebar};
    box-shadow: inset -1px 0 {border};
}}

.grove-statusbar {{
    background-color: {header};
    color: {muted};
    border-top: 1px solid {border};
}}

.grove-statusbar .grove-status-pill {{
    color: {muted};
}}

.grove-statusbar .grove-status-pill:hover {{
    background-color: alpha({fg}, 0.08);
    color: {fg};
}}

.grove-workflow-bar {{
    background-color: {header};
    color: {fg};
    border-bottom: 1px solid {border};
}}

.grove-wf-agent.focused {{
    background-color: alpha({accent}, 0.20);
    box-shadow: inset 0 0 0 1px alpha({accent}, 0.70);
}}

.grove-wf-step.active-step {{
    box-shadow: inset 0 0 0 2px {accent};
}}

.grove-subagents-panel {{
    background-color: {sidebar};
    border-left: 1px solid {border};
}}

.grove-subagents-header {{
    background-color: {header};
    color: {fg};
    border-bottom: 1px solid {border};
}}

.grove-subagents-list .grove-pane {{
    background-color: {term_bg};
    box-shadow: inset 0 0 0 1px {border};
}}

.grove-subagents-list .grove-pane:focus-within {{
    box-shadow: inset 0 0 0 1.5px alpha({accent}, 0.80);
}}

.grove-status-dot {{
    background-color: {accent};
}}

.grove-split > separator, .grove-paned > separator {{ background-color: {border}; }}

.grove-pane {{ background-color: {term_bg}; }}

.grove-pane.framed {{
    box-shadow: inset 0 0 0 1px {border};
}}

.grove-pane:focus-within {{
    box-shadow: none;
}}

.grove-pane.framed:focus-within {{
    box-shadow: inset 0 0 0 1.5px alpha({accent}, 0.78);
}}

.grove-pane-header {{
    background-color: {header};
    border-bottom: 1px solid {border};
    color: {muted};
}}

.grove-pane:focus-within .grove-pane-header {{
    color: {fg};
    background-color: alpha({accent}, 0.10);
}}

.grove-pane:focus-within .grove-pane-dot {{
    background-color: {accent};
}}

.grove-pane-id {{
    background-color: alpha({accent}, 0.20);
    color: {fg};
}}

popover > contents {{
    background-color: {header};
    color: {fg};
    border: 1px solid {border};
}}

popover > contents, popover.menu > contents, popover.menu > contents > stack > box {{
    border-radius: 12px;
}}

popover.menu > contents > stack > box {{ padding: 5px; }}

popover.menu button, .grove-context-menu button {{ border-radius: 8px; }}
popover.menu button:hover, .grove-context-menu button:hover,
.grove-tab-new:hover, .grove-tab .grove-tab-close:hover,
headerbar button.grove-sidebar-toggle:hover {{
    background-color: alpha({fg}, 0.10);
}}

headerbar button.grove-sidebar-toggle:checked {{
    background-color: alpha({accent}, 0.20);
}}
"#
    )
}
