//! Theme engine: plain data plus loading, generation and contrast.
//! No GPUI dependency.

mod contrast;
mod file;
mod flat;
mod generate;
mod glass;

use std::path::{Path, PathBuf};

pub use contrast::{contrast, enforce_contrast};
pub use flat::{INK_HOVER, INK_PRESSED, INK_SELECTED, deck_seed, from_lch, page_seed, to_lch};
pub use generate::generate;

/// sRGB, each channel 0..=1, straight (non-premultiplied) alpha.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }
    pub fn rgb8(r: u8, g: u8, b: u8, a: f32) -> Self {
        Self::new(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, a)
    }
    pub fn white(a: f32) -> Self {
        Self::new(1.0, 1.0, 1.0, a)
    }
    /// `#RRGGBB` or `#RRGGBBAA`.
    pub fn from_hex(s: &str) -> Option<Self> {
        let h = s.trim().strip_prefix('#')?;
        if !h.is_ascii() || (h.len() != 6 && h.len() != 8) {
            return None;
        }
        let byte = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
        let a = if h.len() == 8 { byte(6)? as f32 / 255.0 } else { 1.0 };
        Some(Self::rgb8(byte(0)?, byte(2)?, byte(4)?, a))
    }
    /// `#RRGGBB`, or `#RRGGBBAA` when not opaque.
    pub fn to_hex(self) -> String {
        let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        if self.a >= 1.0 {
            format!("#{:02X}{:02X}{:02X}", q(self.r), q(self.g), q(self.b))
        } else {
            format!("#{:02X}{:02X}{:02X}{:02X}", q(self.r), q(self.g), q(self.b), q(self.a))
        }
    }
    pub fn with_alpha(self, a: f32) -> Self {
        Self { a, ..self }
    }
    /// Composite `self` over an opaque `bg`.
    pub fn over(self, bg: Rgba) -> Rgba {
        let a = self.a.clamp(0.0, 1.0);
        Rgba::new(
            self.r * a + bg.r * (1.0 - a),
            self.g * a + bg.g * (1.0 - a),
            self.b * a + bg.b * (1.0 - a),
            1.0,
        )
    }
}

macro_rules! tokens {
    ($($f:ident),* $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq)]
        pub struct Tokens { $(pub $f: Rgba,)* }
        impl Tokens {
            pub const NAMES: &'static [&'static str] = &[$(stringify!($f)),*];
            pub fn get(&self, name: &str) -> Option<Rgba> {
                match name { $(stringify!($f) => Some(self.$f),)* _ => None }
            }
            pub fn slot(&mut self, name: &str) -> Option<&mut Rgba> {
                match name { $(stringify!($f) => Some(&mut self.$f),)* _ => None }
            }
        }
    };
}

tokens!(
    surface_base, surface_raised, surface_overlay,
    text_primary, text_secondary, text_faint,
    accent, focus_ring, hover, pressed, selected, playing,
    art_missing, art_missing_glyph, coverflow_floor,
    playback_track, playback_fill, glass_tint, glass_rim,
    room_substrate, window_fallback,
);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spring {
    pub stiffness: f32,
    pub damping_ratio: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Motion {
    pub cover_flow: Spring,
    pub spatial_fast: Spring,
    pub spatial_default: Spring,
    pub spatial_slow: Spring,
    pub effects: Spring,
    /// False turns all animation off.
    pub enabled: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Coverflow {
    pub step: f32,
    pub reach: f32,
    pub lift: f32,
    pub near_shrink: f32,
    pub far_shrink: f32,
    pub veil_near: f32,
    pub veil_far: f32,
    pub veil_max: f32,
    pub reflection: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Radii {
    pub player: f32,
    pub player_compact: f32,
    pub group: f32,
    pub button: f32,
    pub cover: f32,
    pub row: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextStyle {
    pub size: f32,
    pub line: f32,
    pub weight: u16,
}

/// Text roles for one size class.
#[derive(Clone, Debug, PartialEq)]
pub struct TypeSet {
    /// Largest step; `album_title_steps` lists the sizes tried in order when a
    /// caption does not fit (the first equals `album_title.size`).
    pub album_title: TextStyle,
    pub album_title_steps: [f32; 3],
    pub artist_line: TextStyle,
    pub artist_entry: TextStyle,
    pub listening_song: TextStyle,
    /// The album under that song.
    pub listening_album: TextStyle,
    pub row: TextStyle,
    pub player_title: TextStyle,
    pub player_subtitle: TextStyle,
    /// What is typed into the search field.
    pub search: TextStyle,
    /// What a search found, and the album under a song of it.
    pub hit: TextStyle,
    pub hit_album: TextStyle,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TypeScale {
    pub wide: TypeSet,
    pub compact: TypeSet,
}

impl TypeScale {
    pub fn set(&self, compact: bool) -> &TypeSet {
        if compact { &self.compact } else { &self.wide }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Fonts {
    /// Titles.
    pub display: String,
    /// Everything else.
    pub body: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Sheen {
    pub angle_deg: f32,
    /// (offset 0..1, white alpha)
    pub stops: Vec<(f32, f32)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shadow {
    pub y: f32,
    pub blur: f32,
    pub spread: f32,
    pub color: Rgba,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GlassRecipe {
    pub radius_compact: f32,
    pub radius_wide: f32,
    pub tint: Rgba,
    pub sheen: Sheen,
    pub shadow: Shadow,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GlassRecipes {
    pub header: GlassRecipe,
    pub caption: GlassRecipe,
    pub player: GlassRecipe,
    pub results: GlassRecipe,
    pub sheet: GlassRecipe,
    /// Shared 1 px rim (white alpha stops).
    pub rim: Sheen,
    /// Room shade stops: (offset, colour with alpha).
    pub room_shade: Vec<(f32, Rgba)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub name: String,
    pub tokens: Tokens,
    pub motion: Motion,
    /// Wide-window cover-flow geometry; see [`Theme::flow`].
    pub coverflow: Coverflow,
    pub coverflow_compact: Coverflow,
    pub radii: Radii,
    pub type_scale: TypeScale,
    pub fonts: Fonts,
    pub glass: GlassRecipes,
    /// Solid colours instead of glass; see [`Theme::make_flat`].
    pub flat: bool,
    /// Non-fatal adjustments made on load (forced damping, nudged colours).
    pub warnings: Vec<String>,
}

impl Theme {
    pub fn flow(&self, compact: bool) -> &Coverflow {
        if compact { &self.coverflow_compact } else { &self.coverflow }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ThemeError {
    pub file: PathBuf,
    /// 1-based.
    pub line: usize,
    /// 1-based.
    pub column: usize,
    pub message: String,
}

impl std::fmt::Display for ThemeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}:{}: {}", self.file.display(), self.line, self.column, self.message)
    }
}
impl std::error::Error for ThemeError {}

/// The built-in Glass theme (`builtin/glass.toml` over the Glass defaults).
pub fn builtin_glass() -> Theme {
    file::parse(Path::new("builtin/glass.toml"), include_str!("builtin/glass.toml"))
        .expect("builtin glass.toml is valid")
}

/// Load a theme from a TOML file.
pub fn load(path: &Path) -> Result<Theme, ThemeError> {
    let src = std::fs::read_to_string(path).map_err(|e| ThemeError {
        file: path.to_path_buf(),
        line: 1,
        column: 1,
        message: format!("cannot read theme: {e}"),
    })?;
    file::parse(path, &src)
}

pub(crate) mod defaults;
