//! Balance a long name across two lines before taking any words away.
//! The record may drift down at rest. The type stays set at the same size.

use gpui::{App, Hsla, SharedString, Window, point, px};

use crate::text::{Line, Look, fit_line, full_line};

#[derive(PartialEq)]
pub(super) struct Setting {
    pub title: SharedString,
    pub artist: SharedString,
    pub album: SharedString,
    pub width: f32,
    pub room: f32,
    pub scale: f32,
    pub theme_rev: u64,
    pub readout: bool,
}

pub(super) struct Words {
    pub width: f32,
    lines: Vec<(Line, f32, f32, bool)>,
}

fn sized(face: &Look, size: f32) -> Look {
    Look { size, line: size * 1.06, ..face.clone() }
}

fn title(text: &str, face: &Look, width: f32, height: f32, window: &Window) -> Vec<Line> {
    let line = full_line(text, face, window);
    let rel = (width / line.width().max(1.0)).min(1.0);
    if rel == 1.0 {
        return vec![line];
    }
    let one = (face.size * rel).floor().max(17.0);
    let two = face.size.min(height / 2.12).floor();
    if rel < 0.78 && two > one {
        // Find the word boundary nearest the optical centre of the shaped
        // line. Do not repeatedly shape every possible prefix of long tags.
        let mid = line.width() * 0.5;
        let split = text
            .match_indices(' ')
            .filter_map(|(i, _)| {
                let (a, b) = line.stretch(&(i..i + 1))?;
                Some((i, ((a + b) * 0.5 - mid).abs()))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((i, distance)) = split {
            let size = (face.size * width / (mid + distance)).floor().clamp(17.0, two);
            if size > one || one == 17.0 {
                let look = sized(face, size);
                return [text[..i].trim_end(), text[i..].trim_start()].map(|s| fit_line(s, &look, width, window)).into();
            }
        }
    }
    vec![fit_line(text, &sized(face, one), width, window)]
}

impl Setting {
    pub fn shape(&self, display: &str, body: &str, window: &Window) -> Words {
        let w = (self.width - 2.0 * (self.width * 0.031).clamp(18.0, 72.0)).max(1.0);
        let short = self.room < 540.0;
        let narrow = self.width <= 700.0 && !short;
        let small = if short {
            14.0
        } else if narrow {
            16.0
        } else {
            (self.room * 0.0275).min(self.width * 0.032).clamp(14.0, 30.0)
        };
        let face = Look { family: body.to_owned().into(), weight: 500.0, size: small, line: small * 1.27, tracking: -0.035 };
        let gap = if short { 4.0 } else { (self.room * 0.014).clamp(6.0, 16.0) };
        let mut credits = Vec::new();
        if !self.readout {
            let mut add = |line: Line, x, y, muted| credits.push((line, x, y, muted));
            match (self.artist.is_empty(), self.album.is_empty()) {
                (false, false) if narrow => {
                    let artist = fit_line(&self.artist, &face, w, window);
                    let album = fit_line(&self.album, &face, w, window);
                    let (artist_x, album_x) = (-artist.width() * 0.5, -album.width() * 0.5);
                    add(artist, artist_x, 0.0, false);
                    add(album, album_x, face.line + 3.0, true);
                }
                (false, false) => {
                    let sep = full_line("  ·  ", &face, window);
                    let album = full_line(&self.album, &face, window);
                    let left = w - sep.width() - album.width().min(w * 0.45);
                    let artist = fit_line(&self.artist, &face, left.max(1.0), window);
                    let right = (w - artist.width() - sep.width()).max(1.0);
                    let album = if album.width() > right { fit_line(&self.album, &face, right, window) } else { album };
                    let start = -0.5 * (artist.width() + sep.width() + album.width());
                    let dot = start + artist.width();
                    let end = dot + sep.width();
                    add(artist, start, 0.0, false);
                    add(sep, dot, 0.0, true);
                    add(album, end, 0.0, true);
                }
                (true, true) => {}
                (without_artist, _) => {
                    let line = fit_line(if without_artist { &self.album } else { &self.artist }, &face, w, window);
                    let start = -0.5 * line.width();
                    add(line, start, 0.0, false);
                }
            }
        }

        let reserved = credits.last().map_or(0.0, |(line, _, y, _)| gap + y + line.height());
        let available = (self.room * 0.255 - reserved).max(18.5);
        let em = (self.room * 0.088).min(self.width * 0.1).clamp(22.0, 108.0).min(available / 1.06);
        let title_face = Look {
            family: display.to_owned().into(),
            weight: 500.0,
            size: em,
            line: em * 1.06,
            tracking: if self.readout { -0.034 } else { -0.04 },
        };
        let mut line_y = 0.0;
        let mut lines = Vec::new();
        let mut width = 0.0_f32;
        for line in title(&self.title, &title_face, w, available, window) {
            width = width.max(line.width());
            let x = line.width() * -0.5;
            let y = line_y;
            line_y += line.height();
            lines.push((line, x, y, false));
        }
        lines.extend(credits.into_iter().map(|(line, x, y, quiet)| (line, x, y + line_y + gap, quiet)));
        Words { width, lines }
    }
}

impl Words {
    pub fn paint(&self, middle: f32, top: f32, inks: [Hsla; 2], window: &mut Window, cx: &mut App) {
        for (line, x, y, quiet) in &self.lines {
            line.paint(point(px(middle + x), px(top + y)), inks[usize::from(*quiet)], window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn long_titles_and_mixed_scripts_leave_space_for_the_deck(cx: &mut gpui::TestAppContext) {
        let fonts = phlow_theme::builtin_glass().fonts;
        let cx = cx.add_empty_window();
        cx.update(|window, _| {
            for (width, room) in [(320.0, 368.0), (390.0, 732.0), (660.0, 313.0), (1440.0, 790.0), (3840.0, 2050.0)] {
                for title in [
                    "An Ordinary Song",
                    "The One With The Unreasonably Long Name (Alternate Version) Live At The Observatory",
                    "हाथों से छू लो तुम मेरा गीत",
                    "夢の中で何度も繰り返される歌の話",
                ] {
                    let set = Setting {
                        title: title.into(),
                        artist: "A Quartet of Musicians with Friends".into(),
                        album: "Collected Sessions From An Otherwise Forgotten Summer".into(),
                        width,
                        room,
                        scale: 1.0,
                        theme_rev: 1,
                        readout: false,
                    };
                    let words = set.shape(&fonts.display, &fonts.body, window);
                    for (line, x, y, _) in &words.lines {
                        assert!(width * 0.5 + x > 0.0 && width * 0.5 + x + line.width() <= width);
                        assert!(y + line.height() <= room * 0.26, "width {width}, room {room}, line bottom {}", y + line.height());
                    }
                }
            }
        });
    }
}
