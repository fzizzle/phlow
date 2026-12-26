//! OKLab and small arithmetic.

/// OKLab: lightness, a, b.
pub type Lab = [f32; 3];

/// From encoded sRGB.
pub fn lab(rgb: [u8; 3]) -> Lab {
    let [r, g, b] = rgb.map(|v| {
        let v = f64::from(v) / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    });
    let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
    let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
    let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();
    [
        (0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s) as f32,
        (1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s) as f32,
        (0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s) as f32,
    ]
}

/// To linear sRGB. Not clamped.
pub fn linear(lab: Lab) -> [f32; 3] {
    let [light, a, b] = lab.map(f64::from);
    let l = (light + 0.3963377774 * a + 0.2158037573 * b).powi(3);
    let m = (light - 0.1055613458 * a - 0.0638541728 * b).powi(3);
    let s = (light - 0.0894841775 * a - 1.291485548 * b).powi(3);
    [
        (4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s) as f32,
        (-1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s) as f32,
        (-0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s) as f32,
    ]
}

/// Whether the hue of a point is a colour and not a rounding error. Two steps of 255 between its
/// channels are none, and one step is worth far more in the dark.
pub(crate) fn has_hue(light: f64, chroma: f64) -> bool {
    light >= 0.09 && chroma >= f64::max(0.0045, 0.0015 / light)
}

/// Linear to encoded sRGB.
pub fn encode(v: f32) -> f32 {
    if v <= 0.0031308 {
        12.92 * v
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

pub fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// `t` held to 0..=1, slow at both ends.
pub fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// FNV-1a over the bytes.
pub fn hash(text: &str) -> u32 {
    text.bytes().fold(0x811C_9DC5, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_colours() {
        for (rgb, known) in [
            ([255; 3], [1.0, 0.0, 0.0]),
            ([255, 0, 0], [0.6280, 0.2249, 0.1258]),
        ] {
            let lab = lab(rgb);
            assert!(
                lab.iter()
                    .zip(known)
                    .all(|(a, b): (&f32, f32)| (a - b).abs() < 0.0005),
                "{rgb:?}: {lab:?}"
            );
        }
        for i in 0..200u32 {
            let rgb = [i * 73 % 256, i * 151 % 256, i * 211 % 256].map(|v| v as u8);
            let back = linear(lab(rgb)).map(|v| encode(v) * 255.0);
            assert!(
                back.iter()
                    .zip(rgb)
                    .all(|(a, b)| (a - f32::from(b)).abs() <= 1.0),
                "{rgb:?}: {back:?}"
            );
        }
        assert_eq!(hash("a"), 0xE40C_292C);
    }
}
