// Curated 8-theme catalogue: 4 deep dark themes + their 4 opposite lights,
// each with hand-tuned secondary chrome surfaces (header, sidebar, border, muted)
// so every panel, tab, border and accent belongs to the same visual world.
//
// 1. Real dark <-> pure white:       Sweet Ambar Blue  /  GitHub Light
// 2. Dark + blue <-> light + blue:   Tokyo Night       /  Tokyo Day
// 3. Dark + purple <-> light + lav:  Dracula           /  Catppuccin Latte
// 4. Dark + beige <-> light + beige: Gruvbox Dark      /  Gruvbox Light
//
// Tuple layout:
// (id, name, kind, bg, fg, header, sidebar, border, muted, accent, palette)
pub const CATALOG: &[(
    &str,
    &str,
    &str,
    &str,
    &str,
    &str,
    &str,
    &str,
    &str,
    &str,
    [&str; 16],
)] = &[
    // ---- 4 Dark Themes ----
    (
        "sweet-ambar-blue",
        "Sweet Ambar Blue",
        "dark",
        "#101013",
        "#fcfcfc",
        "#14161e",
        "#0b0c10",
        "#202638",
        "#7d8599",
        "#0072ff",
        [
            "#232627", "#ed254e", "#71f79f", "#fadd00", "#0072ff", "#d400dc", "#00c1e4", "#fcfcfc",
            "#7f8c8d", "#ff4d6d", "#8efcb2", "#ffe44d", "#3d94ff", "#e84df0", "#38d6f2", "#ffffff",
        ],
    ),
    (
        "tokyo-night",
        "Tokyo Night",
        "dark",
        "#0f121b",
        "#c8d3f5",
        "#141928",
        "#0a0c13",
        "#232b45",
        "#6b769e",
        "#7aa2f7",
        [
            "#151824", "#f7768e", "#9ece6a", "#e0af68", "#7aa2f7", "#bb9af7", "#7dcfff", "#a9b1d6",
            "#414868", "#f7768e", "#9ece6a", "#e0af68", "#7aa2f7", "#bb9af7", "#7dcfff", "#c0caf5",
        ],
    ),
    (
        "dracula",
        "Dracula",
        "dark",
        "#13111c",
        "#f4f2fc",
        "#191627",
        "#0d0b14",
        "#2e2747",
        "#847aa8",
        "#bd93f9",
        [
            "#211f2e", "#ff5555", "#50fa7b", "#f1fa8c", "#bd93f9", "#ff79c6", "#8be9fd", "#f8f8f2",
            "#6272a4", "#ff6e6e", "#69ff94", "#ffffa5", "#d6acff", "#ff92df", "#a4ffff", "#ffffff",
        ],
    ),
    (
        "gruvbox-dark",
        "Gruvbox Dark",
        "dark",
        "#151310",
        "#ebdbb2",
        "#1c1914",
        "#0f0e0b",
        "#332c23",
        "#988870",
        "#e5a93c",
        [
            "#282522", "#cc241d", "#98971a", "#d79921", "#458588", "#b16286", "#689d6a", "#a89984",
            "#928374", "#fb4934", "#b8bb26", "#fabd2f", "#83a598", "#d3869b", "#8ec07c", "#ebdbb2",
        ],
    ),
    // ---- 4 Opposite Light Themes ----
    (
        "github-light",
        "GitHub Light",
        "light",
        "#ffffff",
        "#1f2328",
        "#edf1f6",
        "#f4f6f9",
        "#d0d7de",
        "#656d76",
        "#0969da",
        [
            "#24292f", "#cf222e", "#116329", "#4d2d00", "#0969da", "#8250df", "#1b7c83", "#6e7781",
            "#57606a", "#a40e26", "#1a7f37", "#633c01", "#218bff", "#a475f9", "#3192aa", "#8c959f",
        ],
    ),
    (
        "tokyo-day",
        "Tokyo Day",
        "light",
        "#f1f4fb",
        "#242c47",
        "#dce4f4",
        "#e5ebf8",
        "#bfd0ec",
        "#5d6a94",
        "#2e7de9",
        [
            "#1f2335", "#c64343", "#485e30", "#8c6c3e", "#2e7de9", "#7847bd", "#007197", "#6172b0",
            "#414868", "#f52a65", "#587539", "#8c6c3e", "#2e7de9", "#9854f1", "#007197", "#3760bf",
        ],
    ),
    (
        "catppuccin-latte",
        "Catppuccin Latte",
        "light",
        "#f5f3fa",
        "#2e2942",
        "#e1dcf0",
        "#eae6f5",
        "#cac1e3",
        "#6d658a",
        "#8839ef",
        [
            "#4c4f69", "#d20f39", "#40a02b", "#df8e1d", "#1e66f5", "#8839ef", "#179299", "#acb0be",
            "#5c5f77", "#d20f39", "#40a02b", "#df8e1d", "#1e66f5", "#8839ef", "#179299", "#bcc0cc",
        ],
    ),
    (
        "gruvbox-light",
        "Gruvbox Light",
        "light",
        "#fbf1c7",
        "#282420",
        "#ebdbb2",
        "#f2e5bc",
        "#d5c4a1",
        "#7c6f64",
        "#b57614",
        [
            "#3c3836", "#cc241d", "#98971a", "#d79921", "#458588", "#b16286", "#689d6a", "#7c6f64",
            "#928374", "#9d0006", "#79740e", "#b57614", "#076678", "#8f3f71", "#427b58", "#282828",
        ],
    ),
];
