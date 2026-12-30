//! The accent colors to choose from: solid colors and fixed (never animated) gradients. The accent
//! stays the same everywhere; only album headers, the full-screen player and lyrics take their colors
//! from the cover. No green accents (see docs/BRAND.md).

pub struct AccentPreset {
    pub id: &'static str,
    /// Hover and light variants (0xRRGGBB).
    pub s400: u32,
    /// Text, icons and outlines on the dark surfaces.
    pub s500: u32,
    /// Pressed state.
    pub s600: u32,
    /// Gradient presets: the two colors (135°) of filled accent surfaces (play buttons, sliders).
    pub stops: Option<[u32; 2]>,
    /// Text and icon color on filled accent surfaces.
    pub on_accent: u32,
}

const LIGHT: u32 = 0xffffff;
const DARK: u32 = 0x0b0b10;

const fn preset(
    id: &'static str,
    [s400, s500, s600]: [u32; 3],
    stops: Option<[u32; 2]>,
    on_accent: u32,
) -> AccentPreset {
    AccentPreset {
        id,
        s400,
        s500,
        s600,
        stops,
        on_accent,
    }
}

pub const DEFAULT_ACCENT: &str = "ember";

pub const ACCENT_PRESETS: [AccentPreset; 24] = [
    // "Glut", the brand color of the logo.
    preset(
        "ember",
        [0xffa98a, 0xff7262, 0xff5470],
        Some([0xffa24c, 0xff3d7f]),
        DARK,
    ),
    preset(
        "berry",
        [0xff9db0, 0xff6b8b, 0xf0457a],
        Some([0xff5468, 0xb5179e]),
        DARK,
    ),
    preset(
        "neon",
        [0xf5b0ff, 0xe27cff, 0xc95cff],
        Some([0xf07cff, 0x6d4bff]),
        DARK,
    ),
    preset(
        "dusk",
        [0xd0b8ff, 0xb48cff, 0x9a6bff],
        Some([0x6a5cff, 0xff6fb5]),
        DARK,
    ),
    preset(
        "midnight",
        [0xa8bfff, 0x7f9dff, 0x6680ff],
        Some([0x4f7cff, 0xa14fff]),
        LIGHT,
    ),
    preset(
        "ocean",
        [0x9fe3ff, 0x5fc4ff, 0x4aa3ff],
        Some([0x3fd0ff, 0x5b45f0]),
        DARK,
    ),
    preset(
        "ice",
        [0xd2ecff, 0xa8d4ff, 0x86bdf7],
        Some([0xa1c4fd, 0xc2e9fb]),
        DARK,
    ),
    preset(
        "gold",
        [0xffe58a, 0xffc94d, 0xffb22e],
        Some([0xffe259, 0xffa751]),
        DARK,
    ),
    preset(
        "peach",
        [0xffd2b0, 0xffb08f, 0xff9478],
        Some([0xffcf8a, 0xff8fa3]),
        DARK,
    ),
    preset(
        "slate",
        [0xe6e8ef, 0xc3c8d4, 0xa1a8b8],
        Some([0xe0e3ea, 0x8b93a7]),
        DARK,
    ),
    preset("red", [0xff7a8c, 0xf43f5e, 0xdc2a4b], None, LIGHT),
    preset("coral", [0xffa197, 0xff7363, 0xf2564a], None, DARK),
    preset("orange", [0xffb07a, 0xff8a3d, 0xf27022], None, DARK),
    preset("amber", [0xffd27a, 0xffb224, 0xf29b00], None, DARK),
    preset("yellow", [0xffe680, 0xffd60a, 0xf0c400], None, DARK),
    preset("sand", [0xf2dcc0, 0xe3bf94, 0xc9a06e], None, DARK),
    preset("blossom", [0xffd3de, 0xffadc2, 0xff8aa8], None, DARK),
    preset("pink", [0xff9cc6, 0xff5fa2, 0xf03d88], None, DARK),
    preset("magenta", [0xf2a6ff, 0xe05cfa, 0xc83fe6], None, DARK),
    preset("violet", [0xcaa8ff, 0xa66bff, 0x8f4ff5], None, LIGHT),
    preset("indigo", [0xa9b0ff, 0x7d85ff, 0x626af2], None, LIGHT),
    preset("blue", [0x82b6ff, 0x3d8bff, 0x2272ec], None, LIGHT),
    preset("sky", [0x94ddff, 0x4cc3ff, 0x20a9ee], None, DARK),
    preset("silver", [0xf4f5f8, 0xd6d9e2, 0xb0b5c3], None, DARK),
];

/// The preset with this id; unknown ids (dropped presets) give the default one.
pub fn accent_preset(id: &str) -> &'static AccentPreset {
    let find = |id| ACCENT_PRESETS.iter().find(|p| p.id == id);
    find(id)
        .or_else(|| find(DEFAULT_ACCENT))
        .expect("the default accent exists")
}
