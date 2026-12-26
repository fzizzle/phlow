//! TOML loading and validation.

use crate::*;
use toml::{Table, Value};

struct Ctx<'a> {
    file: &'a Path,
    src: &'a str,
}

impl Ctx<'_> {
    /// 1-based position of `key` inside `[section]` (or of the header when `key`
    /// is empty), falling back to 1:1.
    fn pos(&self, section: &str, key: &str) -> (usize, usize) {
        let lines: Vec<&str> = self.src.lines().collect();
        let start = if section.is_empty() {
            Some(0)
        } else {
            let header = format!("[{section}]");
            lines.iter().position(|l| l.trim() == header).map(|i| i + 1)
        };
        let Some(start) = start else { return (1, 1) };
        if key.is_empty() {
            return (start.max(1), 1);
        }
        for (i, l) in lines.iter().enumerate().skip(start) {
            let t = l.trim_start();
            if !section.is_empty() && t.starts_with('[') {
                break;
            }
            if let Some(rest) = t.strip_prefix(key)
                && rest.trim_start().starts_with('=')
            {
                return (i + 1, l.len() - t.len() + 1);
            }
        }
        (start.max(1), 1)
    }

    fn err(&self, section: &str, key: &str, message: impl Into<String>) -> ThemeError {
        let (line, column) = self.pos(section, key);
        ThemeError { file: self.file.to_path_buf(), line, column, message: message.into() }
    }

    fn offset_err(&self, offset: usize, message: String) -> ThemeError {
        let offset = offset.min(self.src.len());
        let before = &self.src.as_bytes()[..offset];
        let line = before.iter().filter(|&&b| b == b'\n').count() + 1;
        let col_start = before.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
        let column = self.src[col_start..offset].chars().count() + 1;
        ThemeError { file: self.file.to_path_buf(), line, column, message }
    }

    fn table<'t>(&self, parent: &'t Table, path: &str, key: &str) -> Result<Option<&'t Table>, ThemeError> {
        match parent.get(key) {
            None => Ok(None),
            Some(Value::Table(t)) => Ok(Some(t)),
            Some(_) => Err(self.err(path, key, format!("`{key}` must be a table"))),
        }
    }

    fn only(&self, section: &str, t: &Table, allowed: &[&str]) -> Result<(), ThemeError> {
        for key in t.keys() {
            if !allowed.contains(&key.as_str()) {
                return Err(self.err(section, key, format!("unknown key `{key}` in [{section}]")));
            }
        }
        Ok(())
    }

    fn num(&self, section: &str, t: &Table, key: &str) -> Result<Option<f32>, ThemeError> {
        match t.get(key) {
            None => Ok(None),
            Some(Value::Integer(i)) => Ok(Some(*i as f32)),
            Some(Value::Float(f)) => Ok(Some(*f as f32)),
            Some(_) => Err(self.err(section, key, format!("`{key}` must be a number"))),
        }
    }

    fn colour(&self, section: &str, key: &str, v: &Value) -> Result<Rgba, ThemeError> {
        let bad = |m: String| self.err(section, key, m);
        match v {
            Value::String(s) => Rgba::from_hex(s)
                .ok_or_else(|| bad(format!("`{key}`: `{s}` is not #RRGGBB or #RRGGBBAA"))),
            Value::Table(t) => {
                if let Some(k) = t.keys().find(|k| *k != "color" && *k != "alpha") {
                    return Err(bad(format!("`{key}`: unknown key `{k}` (expected `color` and `alpha`)")));
                }
                let Some(Value::String(s)) = t.get("color") else {
                    return Err(bad(format!("`{key}` needs a `color = \"#RRGGBB\"`")));
                };
                let c = Rgba::from_hex(s)
                    .ok_or_else(|| bad(format!("`{key}`: `{s}` is not #RRGGBB or #RRGGBBAA")))?;
                match t.get("alpha") {
                    None => Ok(c),
                    Some(a) => {
                        let a = match a {
                            Value::Integer(i) => *i as f32,
                            Value::Float(f) => *f as f32,
                            _ => return Err(bad(format!("`{key}`: alpha must be a number"))),
                        };
                        if !(0.0..=1.0).contains(&a) {
                            return Err(bad(format!("`{key}`: alpha must be within 0..=1")));
                        }
                        Ok(c.with_alpha(a))
                    }
                }
            }
            _ => Err(bad(format!("`{key}` must be a colour"))),
        }
    }
}

pub fn parse(path: &Path, src: &str) -> Result<Theme, ThemeError> {
    let cx = Ctx { file: path, src };
    let root: Table = src.parse().map_err(|e: toml::de::Error| {
        let msg = e.message().to_string();
        match e.span() {
            Some(r) => cx.offset_err(r.start, msg),
            None => ThemeError { file: path.to_path_buf(), line: 1, column: 1, message: msg },
        }
    })?;

    let name = cx
        .table(&root, "", "meta")?
        .and_then(|m| m.get("name"))
        .and_then(|n| n.as_str().map(str::to_owned))
        .or_else(|| path.file_stem().map(|s| s.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "theme".into());

    let Some(palette) = cx.table(&root, "", "palette")? else {
        return Err(cx.err("", "", "missing [palette] with background, foreground and accent"));
    };
    let seed = |key: &str| -> Result<Rgba, ThemeError> {
        match palette.get(key) {
            Some(v) => cx.colour("palette", key, v),
            None => Err(cx.err("palette", "", format!("[palette] is missing `{key}`"))),
        }
    };
    let mut tokens = generate(seed("background")?, seed("foreground")?, seed("accent")?);

    if let Some(colors) = cx.table(&root, "", "colors")? {
        for (key, v) in colors {
            let c = cx.colour("colors", key, v)?;
            match tokens.slot(key) {
                Some(slot) => *slot = c,
                None => return Err(cx.err("colors", key, format!("unknown colour token `{key}`"))),
            }
        }
    }

    let mut warnings = Vec::new();
    let motion = motion(&cx, &root, &mut warnings)?;
    let (coverflow, coverflow_compact) = coverflow(&cx, &root)?;
    let radii = radii(&cx, &root)?;
    let mut fonts = defaults::fonts();
    if let Some(t) = cx.table(&root, "", "typography")? {
        cx.only("typography", t, &["display", "body"])?;
        for (key, slot) in [("display", &mut fonts.display), ("body", &mut fonts.body)] {
            match t.get(key) {
                None => {}
                Some(Value::String(s)) if !s.trim().is_empty() => *slot = s.clone(),
                Some(_) => return Err(cx.err("typography", key, format!("`{key}` must be a font name"))),
            }
        }
    }

    for n in enforce_contrast(&mut tokens) {
        if n.contains(':') {
            warnings.push(n);
        } else {
            warnings.push(format!("adjusted {n} to meet contrast"));
        }
    }

    Ok(Theme {
        name,
        tokens,
        motion,
        coverflow,
        coverflow_compact,
        radii,
        type_scale: defaults::type_scale(),
        fonts,
        glass: defaults::glass(),
        flat: false,
        warnings,
    })
}

fn spring(cx: &Ctx, section: &str, t: Option<&Table>, mut s: Spring) -> Result<Spring, ThemeError> {
    let Some(t) = t else { return Ok(s) };
    cx.only(section, t, &["stiffness", "damping_ratio"])?;
    if let Some(v) = cx.num(section, t, "stiffness")? {
        if !v.is_finite() || v <= 0.0 {
            return Err(cx.err(section, "stiffness", "stiffness must be finite and greater than 0"));
        }
        s.stiffness = v;
    }
    if let Some(v) = cx.num(section, t, "damping_ratio")? {
        if !v.is_finite() || v <= 0.0 {
            return Err(cx.err(section, "damping_ratio", "damping_ratio must be finite and greater than 0"));
        }
        s.damping_ratio = v;
    }
    Ok(s)
}

fn motion(cx: &Ctx, root: &Table, warnings: &mut Vec<String>) -> Result<Motion, ThemeError> {
    let mut m = defaults::motion();
    let Some(t) = cx.table(root, "", "motion")? else { return Ok(m) };
    cx.only(
        "motion",
        t,
        &["enabled", "cover_flow", "spatial_fast", "spatial_default", "spatial_slow", "effects"],
    )?;
    match t.get("enabled") {
        None => {}
        Some(Value::Boolean(b)) => m.enabled = *b,
        Some(_) => return Err(cx.err("motion", "enabled", "`enabled` must be true or false")),
    }
    let sub = |name: &str| cx.table(t, "motion", name);
    let sec = |name: &str| format!("motion.{name}");
    m.cover_flow = spring(cx, &sec("cover_flow"), sub("cover_flow")?, m.cover_flow)?;
    m.spatial_fast = spring(cx, &sec("spatial_fast"), sub("spatial_fast")?, m.spatial_fast)?;
    m.spatial_default = spring(cx, &sec("spatial_default"), sub("spatial_default")?, m.spatial_default)?;
    m.spatial_slow = spring(cx, &sec("spatial_slow"), sub("spatial_slow")?, m.spatial_slow)?;
    m.effects = spring(cx, &sec("effects"), sub("effects")?, m.effects)?;
    if m.cover_flow.damping_ratio != 1.0 {
        warnings.push(format!(
            "motion.cover_flow damping_ratio {} forced to 1.0 (critical)",
            m.cover_flow.damping_ratio
        ));
        m.cover_flow.damping_ratio = 1.0;
    }
    Ok(m)
}

const FLOW_KEYS: &[&str] = &[
    "step", "reach", "lift", "near_shrink", "far_shrink", "veil_near", "veil_far", "veil_max",
    "reflection",
];

fn apply_flow(
    cx: &Ctx,
    section: &str,
    t: &Table,
    c: &mut Coverflow,
    allowed: &[&str],
) -> Result<(), ThemeError> {
    cx.only(section, t, allowed)?;
    // (key, slot, allow zero)
    let fields: [(&str, &mut f32, bool); 9] = [
        ("step", &mut c.step, false),
        ("reach", &mut c.reach, false),
        ("lift", &mut c.lift, false),
        ("near_shrink", &mut c.near_shrink, false),
        ("far_shrink", &mut c.far_shrink, false),
        ("veil_near", &mut c.veil_near, true),
        ("veil_far", &mut c.veil_far, true),
        ("veil_max", &mut c.veil_max, true),
        ("reflection", &mut c.reflection, true),
    ];
    for (key, slot, zero_ok) in fields {
        if let Some(v) = cx.num(section, t, key)? {
            let low_ok = if zero_ok { v >= 0.0 } else { v > 0.0 };
            if !v.is_finite() || !low_ok || v > 1.0 {
                let range = if zero_ok { "0 to 1" } else { "above 0 and at most 1" };
                return Err(cx.err(section, key, format!("{key} must be finite and {range}")));
            }
            *slot = v;
        }
    }
    Ok(())
}

fn coverflow(cx: &Ctx, root: &Table) -> Result<(Coverflow, Coverflow), ThemeError> {
    let (mut wide, mut compact) = (defaults::coverflow_wide(), defaults::coverflow_compact());
    if let Some(t) = cx.table(root, "", "coverflow")? {
        // Shared keys (shrink, veil, reflection) apply to both; the compact
        // sub-table then overrides step, reach and lift for compact windows.
        let (cs, cr, cl) = (compact.step, compact.reach, compact.lift);
        let mut keys = FLOW_KEYS.to_vec();
        keys.push("compact");
        apply_flow(cx, "coverflow", t, &mut wide, &keys)?;
        let mut shared = wide;
        shared.step = cs;
        shared.reach = cr;
        shared.lift = cl;
        compact = shared;
        if let Some(c) = cx.table(t, "coverflow", "compact")? {
            apply_flow(cx, "coverflow.compact", c, &mut compact, &["step", "reach", "lift"])?;
        }
    }
    Ok((wide, compact))
}

fn radii(cx: &Ctx, root: &Table) -> Result<Radii, ThemeError> {
    let mut r = defaults::radii();
    let Some(t) = cx.table(root, "", "shape")? else { return Ok(r) };
    cx.only("shape", t, &["player", "player_compact", "group", "button", "cover", "row"])?;
    let fields: [(&str, &mut f32); 6] = [
        ("player", &mut r.player),
        ("player_compact", &mut r.player_compact),
        ("group", &mut r.group),
        ("button", &mut r.button),
        ("cover", &mut r.cover),
        ("row", &mut r.row),
    ];
    for (key, slot) in fields {
        if let Some(v) = cx.num("shape", t, key)? {
            if !v.is_finite() || v < 0.0 {
                return Err(cx.err("shape", key, format!("{key} must be finite and not negative")));
            }
            *slot = v;
        }
    }
    Ok(r)
}
