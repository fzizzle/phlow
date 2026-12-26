//! Changes one setting in the text of `config.toml` and leaves every other
//! character where it is: comments, order, spaces and line ends are the
//! person's, not ours.

use std::ops::Range;

use phlow_ui::settings::{Change, Saved};
use toml_edit::{Array, Document, Item, Table};

use crate::config::{self, FOLDERS, MOTION, PHOTOS, THEME};

/// `text` with `change` in it. `Err` says why it stays as it is: then there is a
/// mistake in it, or the change cannot be made without touching more. `used` is
/// what is in use: its folders are meant where the file names none.
pub fn edit(text: &str, change: &Change, used: &Saved) -> Result<String, String> {
    let (bom, body) = match text.strip_prefix('\u{feff}') {
        Some(body) => ("\u{feff}", body),
        None => ("", text),
    };
    let before = config::read(body, used);
    if let Some(problem) = before.problems.first() {
        return Err(problem.to_string());
    }
    let mut wanted = before.saved.clone();
    change.apply(&mut wanted);
    if wanted == before.saved {
        return Ok(text.into());
    }
    let doc = Document::parse(body).map_err(|e| e.message().to_string())?;
    let after = match change {
        Change::Theme(name) => set(body, &doc, THEME, &config::quoted(name)),
        Change::Motion(v) => set(body, &doc, MOTION, &format!("\"{}\"", config::motion(*v))),
        Change::ArtistPhotos(v) => set(body, &doc, PHOTOS, &v.to_string()),
        Change::AddFolder(dir) => match folders(&doc) {
            Some((array, span)) => add(body, array, span, &config::quoted(dir)),
            None => None,
        },
        Change::RemoveFolder(dir) => match folders(&doc) {
            Some((array, span)) => remove(body, array, span, dir),
            None => None,
        },
    };
    // A file that has no list means the one in use, which is written out then.
    let after = after.or_else(|| {
        let list: Vec<_> = wanted.folders.iter().map(|d| config::quoted(d)).collect();
        doc.get(FOLDERS).is_none().then(|| insert(body, &doc, FOLDERS, &format!("[{}]", list.join(", "))))
    });
    // Nothing is written that does not say just what it should.
    let after = after.filter(|after| {
        let read = config::read(after, used);
        read.problems.is_empty() && read.saved == wanted && others(after) == others(body) && comments(after) == comments(body)
    });
    after.map(|after| format!("{bom}{after}")).ok_or_else(|| "this file is too unusual to change from here".into())
}

/// What is in the file that this version does not know.
fn others(text: &str) -> Option<toml::Table> {
    let mut table = text.parse::<toml::Table>().ok()?;
    for key in [FOLDERS, THEME, MOTION, PHOTOS] {
        table.remove(key);
    }
    Some(table)
}

/// Every comment, in its order.
fn comments(text: &str) -> Vec<&str> {
    let (mut found, mut rest) = (Vec::new(), text);
    while let Some(at) = rest.find(['#', '"', '\'']) {
        rest = &rest[at..];
        if rest.starts_with('#') {
            let end = rest.find('\n').unwrap_or(rest.len());
            found.push(rest[..end].trim_end());
            rest = &rest[end..];
            continue;
        }
        // Over the string. What looks like a comment in it is none.
        let quote = &rest[..1];
        let long = quote.repeat(3);
        let close = if rest.starts_with(&long) { long.as_str() } else { quote };
        rest = &rest[close.len()..];
        while !rest.is_empty() && !rest.starts_with(close) {
            let mut chars = rest.chars();
            if chars.next() == Some('\\') && quote == "\"" {
                chars.next();
            }
            rest = chars.as_str();
        }
        rest = rest.strip_prefix(close).unwrap_or(rest);
        if close.len() == 3 {
            // Two more can stand right before the end.
            rest = rest.trim_start_matches(quote);
        }
    }
    found
}

fn splice(text: &str, at: Range<usize>, with: &str) -> String {
    format!("{}{with}{}", &text[..at.start], &text[at.end..])
}

fn newline(text: &str) -> &'static str {
    if text.contains("\r\n") { "\r\n" } else { "\n" }
}

fn line_start(text: &str, at: usize) -> usize {
    text[..at].rfind('\n').map_or(0, |n| n + 1)
}

/// Where the line of `at` ends, after its line break.
fn line_end(text: &str, at: usize) -> usize {
    text[at..].find('\n').map_or(text.len(), |n| at + n + 1)
}

fn set(text: &str, doc: &Document<&str>, key: &str, value: &str) -> Option<String> {
    match doc.get(key) {
        Some(item) => Some(splice(text, item.span()?, value)),
        None => Some(insert(text, doc, key, value)),
    }
}

/// Puts a new key behind the others, and before the first table.
fn insert(text: &str, doc: &Document<&str>, key: &str, value: &str) -> String {
    let nl = newline(text);
    let table = first_table(doc.as_table()).map(|at| {
        // The comment right above a table is about the table.
        let mut at = line_start(text, at);
        while at > 0 {
            let above = line_start(text, at - 1);
            if !text[above..at].trim_start().starts_with('#') {
                break;
            }
            at = above;
        }
        at
    });
    let at = table.unwrap_or(text.len());
    let (head, tail) = text.split_at(at);
    let last = head.trim_end_matches(['\r', '\n']).rsplit('\n').next().unwrap_or("");
    let mut line = String::new();
    if !head.is_empty() && !head.ends_with('\n') {
        line.push_str(nl);
    }
    // Behind a comment it would look like what the comment is about.
    if last.trim_start().starts_with('#') && !head.ends_with(&format!("{nl}{nl}")) {
        line.push_str(nl);
    }
    line.push_str(&format!("{key} = {value}{nl}"));
    if !tail.is_empty() {
        line.push_str(nl);
    }
    format!("{head}{line}{tail}")
}

/// Where the header of the first table is.
fn first_table(table: &Table) -> Option<usize> {
    table
        .iter()
        .filter_map(|(_, item)| match item {
            Item::Table(t) if t.is_dotted() || t.is_implicit() => first_table(t),
            Item::Table(t) => [t.span().map(|s| s.start), first_table(t)].into_iter().flatten().min(),
            Item::ArrayOfTables(a) => a.iter().filter_map(|t| t.span()).map(|s| s.start).min(),
            _ => None,
        })
        .min()
}

fn folders<'a>(doc: &'a Document<&str>) -> Option<(&'a Array, Range<usize>)> {
    let array = doc.get(FOLDERS)?.as_array()?;
    Some((array, array.span()?))
}

/// The comma behind `from`, before `end`. Not one in a comment.
fn comma(text: &str, from: usize, end: usize) -> Option<usize> {
    let mut comment = false;
    for (i, c) in text[from..end].char_indices() {
        match c {
            '\n' => comment = false,
            '#' => comment = true,
            ',' if !comment => return Some(from + i),
            _ => {}
        }
    }
    None
}

fn indent(text: &str, at: usize) -> Option<&str> {
    let before = &text[line_start(text, at)..at];
    before.trim().is_empty().then_some(before)
}

fn add(text: &str, array: &Array, span: Range<usize>, value: &str) -> Option<String> {
    let nl = newline(text);
    let close = span.end - 1;
    let Some(last) = array.iter().last() else {
        // Nothing in it but, perhaps, a comment.
        return Some(match indent(text, close) {
            Some(space) if text[span.clone()].contains('\n') => {
                let at = close - space.len();
                splice(text, at..at, &format!("{space}    {value},{nl}"))
            }
            _ => splice(text, close..close, value),
        });
    };
    let last = last.span()?;
    let comma = comma(text, last.end, close);
    let behind = comma.map_or(last.end, |c| c + 1);
    let line = line_end(text, behind);
    if line > close {
        // The bracket is on the same line.
        return Some(match comma {
            Some(_) => splice(text, behind..behind, &format!(" {value},")),
            None => splice(text, behind..behind, &format!(", {value}")),
        });
    }
    let space = indent(text, last.start).unwrap_or("    ");
    let new = format!("{space}{value}{}{nl}", if comma.is_some() { "," } else { "" });
    let with = splice(text, line..line, &new);
    Some(if comma.is_some() { with } else { splice(&with, last.end..last.end, ",") })
}

fn remove(text: &str, array: &Array, span: Range<usize>, dir: &str) -> Option<String> {
    let close = span.end - 1;
    let values: Vec<_> = array.iter().collect();
    let spans = values.iter().map(|v| v.span()).collect::<Option<Vec<_>>>()?;
    let mut text = text.to_string();
    // From the back: what is before stays where it was, up to the last cut.
    let mut whole = close;
    for (i, value) in values.iter().enumerate().rev().filter(|(_, v)| v.as_str() == Some(dir)) {
        let item = value.span()?;
        let end = spans.get(i + 1).map_or(close, |next| next.start).min(whole);
        let comma = comma(&text, item.end, end);
        let behind = comma.map_or(item.end, |c| c + 1);
        let line = line_end(&text, behind);
        let rest = text[behind..line].trim();
        let own_line = indent(&text, item.start).is_some() && text[behind..line].ends_with('\n');
        let cut = if own_line && rest.is_empty() {
            line_start(&text, item.start)..line
        } else if own_line && rest.starts_with('#') {
            // Its comment stays, where it was.
            item.start..line - text[behind..line].trim_start().len()
        } else if comma.is_none() && i > 0 && text[spans[i - 1].end..item.start].trim() == "," {
            // The last of a line goes with the comma before it.
            spans[i - 1].end..item.end
        } else {
            let space = text[behind..].len() - text[behind..].trim_start_matches([' ', '\t']).len();
            item.start..behind + space
        };
        whole = cut.start;
        text.replace_range(cut, "");
    }
    Some(text)
}
