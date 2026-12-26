use phlow_theme::*;
use std::path::PathBuf;

fn rgb(s: &str) -> Rgba {
    Rgba::from_hex(s).unwrap()
}
fn hex(c: Rgba) -> String {
    c.to_hex()
}
/// A theme file in a temp dir that lives as long as this value.
struct Tmp {
    _dir: tempfile::TempDir,
    path: PathBuf,
}
impl std::ops::Deref for Tmp {
    type Target = std::path::Path;
    fn deref(&self) -> &std::path::Path {
        &self.path
    }
}
fn write_tmp(s: &str) -> Tmp {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.toml");
    std::fs::write(&path, s).unwrap();
    Tmp { _dir: dir, path }
}
const SEEDS: &str = r##"[meta]
name = "Seeds"
appearance = "dark"
[palette]
background = "#1e1e2e"
foreground = "#cdd6f4"
accent = "#cba6f7""##;

#[test]
fn builtin_glass_values() {
    let t = builtin_glass();
    assert_eq!(hex(t.tokens.surface_base), "#101419");
    assert_eq!(t.motion.cover_flow.stiffness, 400.0);
    assert_eq!(t.radii.player, 18.0);
    assert_eq!(t.radii.player_compact, 16.0);
    assert_eq!(hex(t.tokens.text_primary), "#FFFFFF");
    assert_eq!(t.tokens.text_secondary.a, 0.72);
    assert_eq!(t.tokens.text_faint.a, 0.58);
    assert_eq!(hex(t.tokens.room_substrate), "#20202D");
    assert_eq!(hex(t.tokens.window_fallback), "#191925");
    assert_eq!(hex(t.tokens.art_missing), "#35434B");
    assert_eq!(hex(t.tokens.art_missing_glyph), "#C6CFD1");
    assert_eq!(hex(t.tokens.focus_ring), "#C1F5EC");
    assert_eq!(hex(t.tokens.accent), "#C1F5EC");
    assert_eq!(hex(t.tokens.playing), "#FFFFFF");
    assert_eq!(hex(t.tokens.playback_fill.with_alpha(1.0)), "#FFFFFF");
    assert_eq!(t.tokens.playback_fill.a, 0.94);
    assert_eq!(t.tokens.playback_track.a, 0.24);
    assert_eq!(t.tokens.hover.a, 0.075);
    assert_eq!(t.tokens.pressed.a, 0.14);
    assert_eq!(t.tokens.selected.a, 0.12);
    assert!(t.motion.enabled);
    assert_eq!(t.motion.spatial_default.damping_ratio, 0.82);
    assert_eq!(t.coverflow.far_shrink, 0.035);
    assert_eq!(t.glass.header.radius_wide, 13.0);
    assert_eq!(t.glass.player.radius_compact, 16.0);
    assert_eq!(t.glass.player.radius_wide, 18.0);
    assert_eq!(t.glass.header.shadow.y, 8.0);
    assert_eq!(t.glass.header.shadow.spread, -6.0);
    assert_eq!(t.glass.rim.angle_deg, 157.0);
    assert_eq!(t.glass.rim.stops.len(), 6);
    assert_eq!(t.glass.room_shade.len(), 4);
    assert_eq!(t.type_scale.wide.album_title.size, 32.0);
    assert_eq!(t.type_scale.compact.album_title.size, 23.0);
    assert_eq!(t.type_scale.wide.album_title.weight, 700);
    assert_eq!(t.fonts.display, "Inter Display");
    assert!(t.warnings.is_empty(), "{:?}", t.warnings);
}

#[test]
fn glass_passes_its_own_contrast_checks() {
    let mut t = builtin_glass().tokens;
    assert!(enforce_contrast(&mut t).is_empty());
}

#[test]
fn three_seed_theme_loads_and_passes_contrast() {
    let t = load(&write_tmp(SEEDS)).unwrap();
    assert_eq!(t.name, "Seeds");
    assert!(contrast(t.tokens.text_primary, t.tokens.surface_base) >= 4.5);
    assert!(contrast(t.tokens.text_secondary, t.tokens.surface_base) >= 4.5);
    assert!(contrast(t.tokens.focus_ring, t.tokens.surface_base) >= 3.0);
    assert!(contrast(t.tokens.accent, t.tokens.surface_base) >= 3.0);
}

#[test]
fn failing_pair_is_nudged() {
    let mut tk = generate(rgb("#808080"), rgb("#8a8a8a"), rgb("#909090"));
    let changed = enforce_contrast(&mut tk);
    assert!(!changed.is_empty());
    assert!(changed.iter().any(|n| n == "text_primary"));
    assert!(contrast(tk.text_primary, tk.surface_base) >= 4.5);
    assert!(contrast(tk.text_secondary, tk.surface_base) >= 4.5);
    assert!(contrast(tk.accent, tk.surface_base) >= 3.0);
}

#[test]
fn contrast_is_wcag() {
    let c = contrast(rgb("#000000"), rgb("#FFFFFF"));
    assert!((c - 21.0).abs() < 0.01);
    assert!((contrast(rgb("#777777"), rgb("#777777")) - 1.0).abs() < 1e-4);
}

#[test]
fn parse_error_has_position() {
    let e = load(&write_tmp("[meta\nname=1")).unwrap_err();
    assert_eq!(e.line, 1);
    assert!(e.column >= 1);
}

#[test]
fn missing_file_is_an_error() {
    let e = load(std::path::Path::new("/nonexistent/phlow/none.toml")).unwrap_err();
    assert!(!e.message.is_empty());
}

#[test]
fn flow_differs_by_size_class() {
    let t = builtin_glass();
    let c = t.flow(true);
    assert_eq!((c.step, c.reach, c.lift), (0.18, 0.60, 0.14));
    let w = t.flow(false);
    assert_eq!((w.step, w.reach, w.lift), (0.215, 0.68, 0.10));
    assert_eq!((c.near_shrink, c.far_shrink), (0.26, 0.035));
    assert_eq!((w.veil_near, w.veil_far, w.veil_max, w.reflection), (0.84, 0.03, 0.93, 0.26));
}

#[test]
fn motion_off_loads() {
    let t = load(&write_tmp(&format!("{SEEDS}\n[motion]\nenabled = false\n"))).unwrap();
    assert!(!t.motion.enabled);
}

#[test]
fn zero_and_nan_stiffness_are_rejected_with_position() {
    let src = format!("{SEEDS}\n[motion.spatial_fast]\nstiffness = 0\n");
    let e = load(&write_tmp(&src)).unwrap_err();
    assert!(e.message.contains("stiffness"), "{}", e.message);
    assert_eq!(e.line, src.lines().count());
    let e = load(&write_tmp(&format!("{SEEDS}\n[motion.effects]\nstiffness = nan\n"))).unwrap_err();
    assert!(e.message.contains("stiffness"));
}

#[test]
fn bad_coverflow_values_are_rejected() {
    assert!(load(&write_tmp(&format!("{SEEDS}\n[coverflow]\nstep = 0\n"))).is_err());
    assert!(load(&write_tmp(&format!("{SEEDS}\n[coverflow]\nveil_max = 1.5\n"))).is_err());
    assert!(load(&write_tmp(&format!("{SEEDS}\n[coverflow.compact]\nreach = -1\n"))).is_err());
}

#[test]
fn cover_flow_damping_is_forced_critical_with_a_warning() {
    let t = load(&write_tmp(&format!("{SEEDS}\n[motion.cover_flow]\ndamping_ratio = 0.7\n"))).unwrap();
    assert_eq!(t.motion.cover_flow.damping_ratio, 1.0);
    assert!(t.warnings.iter().any(|w| w.contains("cover_flow")));
}

#[test]
fn colour_overrides_apply_and_get_checked() {
    let t = load(&write_tmp(&format!(
        "{SEEDS}\n[colors]\nhover = {{ color = \"#FF0000\", alpha = 0.3 }}\ntext_primary = \"#1e1e2f\"\n"
    )))
    .unwrap();
    assert_eq!(t.tokens.hover.a, 0.3);
    assert!(contrast(t.tokens.text_primary, t.tokens.surface_base) >= 4.5);
    assert!(t.warnings.iter().any(|w| w.contains("text_primary")));
}

#[test]
fn unknown_keys_are_rejected() {
    for extra in [
        "[motion]\nbogus = 1",
        "[motion.effects]\nstiff = 1",
        "[coverflow]\nstepp = 0.2",
        "[coverflow.compact]\nnear_shrink = 0.2",
        "[shape]\nround = 3",
    ] {
        let e = load(&write_tmp(&format!("{SEEDS}\n{extra}\n"))).unwrap_err();
        assert!(e.message.contains("unknown key"), "{extra}: {}", e.message);
    }
}

#[test]
fn unreachable_contrast_is_reported() {
    let mut tk = generate(rgb("#808080"), rgb("#8a8a8a"), rgb("#909090"));
    // Grey base plus a black hover wash: no single text colour reaches 4.5:1 on both.
    tk.hover = Rgba::new(0.0, 0.0, 0.0, 1.0);
    let out = enforce_contrast(&mut tk);
    assert!(out.iter().any(|n| n.contains("still below")), "{out:?}");
    assert!(!out.iter().any(|n| n == "text_primary" || n == "text_secondary"), "a failing token is not also reported as fixed: {out:?}");
}

#[test]
fn text_is_checked_on_hover_pressed_and_room() {
    let mut tk = builtin_glass().tokens;
    tk.room_substrate = Rgba::new(0.9, 0.9, 0.9, 1.0);
    let out = enforce_contrast(&mut tk);
    assert!(out.iter().any(|n| n.starts_with("text_primary")), "room substrate is a checked backdrop: {out:?}");
}

#[test]
fn inline_colour_tables_reject_unknown_keys() {
    let e = load(&write_tmp(&format!("{SEEDS}\n[colors]\nhover = {{ color = \"#FFFFFF\", aplha = 0.5 }}\n"))).unwrap_err();
    assert!(e.message.contains("aplha"), "{}", e.message);
}
