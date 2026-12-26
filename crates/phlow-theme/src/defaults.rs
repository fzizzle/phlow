//! Glass defaults for everything a theme file may leave out.

use crate::*;

pub fn motion() -> Motion {
    let s = |stiffness, damping_ratio| Spring { stiffness, damping_ratio };
    Motion {
        cover_flow: s(400.0, 1.0),
        spatial_fast: s(800.0, 0.9),
        spatial_default: s(500.0, 0.82),
        spatial_slow: s(220.0, 0.8),
        effects: s(1600.0, 1.0),
        enabled: true,
    }
}

fn flow_shared(step: f32, reach: f32, lift: f32) -> Coverflow {
    Coverflow {
        step,
        reach,
        lift,
        near_shrink: 0.26,
        far_shrink: 0.035,
        veil_near: 0.84,
        veil_far: 0.03,
        veil_max: 0.93,
        reflection: 0.26,
    }
}
pub fn coverflow_wide() -> Coverflow {
    flow_shared(0.215, 0.68, 0.10)
}
pub fn coverflow_compact() -> Coverflow {
    flow_shared(0.18, 0.60, 0.14)
}

pub fn radii() -> Radii {
    Radii { player: 18.0, player_compact: 16.0, group: 13.0, button: 11.0, cover: 8.0, row: 8.0 }
}

pub fn fonts() -> Fonts {
    Fonts { display: "Inter Display".into(), body: "Inter".into() }
}

fn t(size: f32, line: f32, weight: u16) -> TextStyle {
    TextStyle { size, line, weight }
}

pub fn type_scale() -> TypeScale {
    TypeScale {
        wide: TypeSet {
            album_title: t(32.0, 40.0, 700),
            album_title_steps: [32.0, 26.0, 22.0],
            artist_line: t(17.0, 22.0, 450),
            artist_entry: t(40.0, 52.0, 650),
            listening_song: t(38.0, 46.0, 630),
            listening_album: t(19.0, 26.0, 500),
            row: t(16.0, 22.0, 500),
            player_title: t(16.0, 22.0, 600),
            player_subtitle: t(14.0, 20.0, 450),
            search: t(16.0, 22.0, 500),
            hit: t(15.0, 20.0, 500),
            hit_album: t(13.0, 18.0, 450),
        },
        compact: TypeSet {
            album_title: t(23.0, 30.0, 700),
            album_title_steps: [23.0, 20.0, 18.0],
            artist_line: t(15.0, 19.0, 450),
            artist_entry: t(27.0, 36.0, 650),
            listening_song: t(26.0, 32.0, 630),
            listening_album: t(16.0, 22.0, 500),
            row: t(16.0, 22.0, 500),
            player_title: t(14.0, 20.0, 600),
            player_subtitle: t(13.0, 18.0, 450),
            search: t(15.0, 20.0, 500),
            hit: t(15.0, 20.0, 500),
            hit_album: t(13.0, 18.0, 450),
        },
    }
}

fn sheen(angle_deg: f32, hex_alpha: [u8; 3], at: [f32; 3]) -> Sheen {
    sheen_of(angle_deg, hex_alpha.map(|a| a as f32 / 255.0), at)
}

fn sheen_of(angle_deg: f32, alpha: [f32; 3], at: [f32; 3]) -> Sheen {
    Sheen { angle_deg, stops: at.into_iter().zip(alpha).collect() }
}

fn c(hex: &str) -> Rgba {
    Rgba::from_hex(hex).expect("valid default colour")
}

pub fn glass() -> GlassRecipes {
    let rim = Sheen {
        angle_deg: 157.0,
        stops: [
            (0.0, 0xF0u8),
            (0.18, 0x4A),
            (0.35, 0x24),
            (0.59, 0x80),
            (0.77, 0x27),
            (1.0, 0xC9),
        ]
        .into_iter()
        .map(|(o, a)| (o, a as f32 / 255.0))
        .collect(),
    };
    GlassRecipes {
        header: GlassRecipe {
            radius_compact: 13.0,
            radius_wide: 13.0,
            tint: Rgba::white(0.06),
            sheen: sheen(165.0, [0x30, 0x0C, 0x1A], [0.0, 0.46, 1.0]),
            shadow: Shadow { y: 8.0, blur: 22.0, spread: -6.0, color: c("#0402124D") },
        },
        caption: GlassRecipe {
            radius_compact: 11.0,
            radius_wide: 11.0,
            tint: c("#1A1820").with_alpha(0.38),
            sheen: sheen(165.0, [0x24, 0x0F, 0x17], [0.0, 0.45, 1.0]),
            shadow: Shadow { y: 6.0, blur: 20.0, spread: -4.0, color: c("#0E021035") },
        },
        player: GlassRecipe {
            radius_compact: 16.0,
            radius_wide: 18.0,
            tint: c("#1A1820").with_alpha(0.36),
            sheen: sheen(176.0, [0x26, 0x14, 0x1D], [0.0, 0.55, 1.0]),
            shadow: Shadow { y: 12.0, blur: 36.0, spread: 0.0, color: c("#0803113B") },
        },
        results: GlassRecipe {
            radius_compact: 12.0,
            radius_wide: 12.0,
            tint: c("#10161E").with_alpha(0.46),
            sheen: sheen_of(168.0, [0.08, 0.03, 0.06], [0.0, 0.42, 1.0]),
            // Results and sheets have no colour of their own: black at 0x59.
            shadow: Shadow { y: 18.0, blur: 56.0, spread: 0.0, color: c("#00000059") },
        },
        sheet: GlassRecipe {
            radius_compact: 12.0,
            radius_wide: 12.0,
            tint: c("#101820").with_alpha(0.50),
            sheen: sheen_of(165.0, [0.12, 0.05, 0.08], [0.0, 0.45, 1.0]),
            shadow: Shadow { y: 18.0, blur: 56.0, spread: 0.0, color: c("#00000059") },
        },
        rim,
        room_shade: vec![
            (0.0, c("#0D061942")),
            (0.38, c("#120A1A0D")),
            (0.63, c("#09071B63")),
            (1.0, c("#0609184A")),
        ],
    }
}
