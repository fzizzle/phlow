//! What is asked of Wikidata, MusicBrainz and Wikimedia Commons, and how their
//! answers are read. An answer that is not what was asked for is an error, and
//! never means that there is no picture.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::Value;

use super::PhotoCredit;
use super::transport::{Answer, Transport};
use crate::text::fold;

const WIKIDATA: &str = "www.wikidata.org";
const MUSICBRAINZ: &str = "musicbrainz.org";
const COMMONS: &str = "commons.wikimedia.org";
const UPLOAD: &str = "upload.wikimedia.org";
/// The only ones that are ever asked, after a redirect too.
const HOSTS: [&str; 4] = [WIKIDATA, MUSICBRAINZ, COMMONS, UPLOAD];

/// Most of one question.
const FILES_AT_ONCE: usize = 50;
/// File names in other scripts are long once encoded, and servers refuse long addresses.
const LONGEST_URL: usize = 6000;

const REDIRECTS: usize = 4;
/// How often a service is asked in a row when the answer is to come back later. MusicBrainz
/// says so to about every second question when it is busy, for a second each.
const TURNS: u32 = 6;
/// A longer wait than this is not slept through but left for the next try.
const PATIENCE: Duration = Duration::from_secs(120);

/// Why there is no answer.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Fail {
    /// Something else is to be done first.
    Stopped,
    /// The service has no time just now. The question can be asked again: [`Web`] waits
    /// until it may, but others can be asked first.
    Busy,
    /// No way there, or an answer that is not what was asked for.
    Unreachable,
    /// The server says when to come back.
    Later(Duration),
    /// The server's own word on this one question.
    Status(u16),
}

/// How long things take. Tests are faster.
#[derive(Clone, Debug)]
pub struct Waits {
    /// Between two questions to MusicBrainz, which wants one a second at most.
    pub musicbrainz: Duration,
    /// No more questions than this in this time to Wikidata and Commons together, since
    /// Wikimedia may count them as one. The limit is 10 a minute for a program that does not say how to reach
    /// who made it, and 200 for one that does: see [`USER_AGENT`](super::transport::USER_AGENT).
    pub wikimedia: (usize, Duration),
    /// Between two questions to them.
    pub apart: Duration,
    /// After a server that is busy and does not say for how long.
    pub busy: Duration,
    /// The same for the search of Wikidata, which is often busy for some seconds.
    pub search_busy: Duration,
    /// Before it is tried again: after the first time, and after every other.
    pub again: [Duration; 2],
    /// Between two messages.
    pub message: Duration,
}

impl Default for Waits {
    fn default() -> Self {
        Self {
            musicbrainz: Duration::from_millis(1100),
            wikimedia: (9, Duration::from_secs(61)),
            apart: Duration::from_millis(500),
            busy: Duration::from_secs(60),
            search_busy: Duration::from_secs(5),
            again: [Duration::from_secs(5 * 60), Duration::from_secs(60 * 60)],
            message: Duration::from_secs(1),
        }
    }
}

pub(super) struct Web {
    transport: Arc<dyn Transport>,
    waits: Waits,
    /// When each service may be asked again.
    quiet: HashMap<&'static str, Instant>,
    /// How often each service said in a row that it is busy.
    turns: HashMap<&'static str, u32>,
    /// The last questions to Wikidata and Commons.
    lately: VecDeque<Instant>,
}

/// Wikidata and Commons count as one.
fn service(host: &'static str) -> &'static str {
    if host == COMMONS { WIKIDATA } else { host }
}

impl Web {
    pub(super) fn new(transport: Arc<dyn Transport>, waits: Waits) -> Self {
        Self { transport, waits, quiet: HashMap::new(), turns: HashMap::new(), lately: VecDeque::new() }
    }

    fn wait(&self, host: &'static str) -> Duration {
        let mut until = self.quiet.get(service(host)).copied();
        if service(host) == WIKIDATA {
            let (most, within) = self.waits.wikimedia;
            let full = self.lately.len().checked_sub(most).map(|i| self.lately[i] + within);
            let last = self.lately.back().map(|at| *at + self.waits.apart);
            until = until.max(full).max(last);
        }
        until.map_or(Duration::ZERO, |t| t.saturating_duration_since(Instant::now()))
    }

    /// Whether MusicBrainz can be asked before Wikidata and Commons can.
    pub(super) fn musicbrainz_is_sooner(&self) -> bool {
        self.wait(MUSICBRAINZ) < self.wait(WIKIDATA)
    }

    /// `rest` waits, and returns false when something else is to be done.
    pub(super) fn get(&mut self, url: &str, rest: &dyn Fn(Duration) -> bool) -> Result<Answer, Fail> {
        let mut url = url.to_owned();
        let mut hops = 0;
        loop {
            let host = allowed_host(&url).ok_or(Fail::Unreachable)?;
            let left = self.wait(host);
            if !left.is_zero() {
                if left > PATIENCE {
                    return Err(Fail::Later(left));
                }
                if !rest(left) {
                    return Err(Fail::Stopped);
                }
            }
            // Somebody may have turned it off while the server that leads here was asked.
            if hops > 0 && !rest(Duration::ZERO) {
                return Err(Fail::Stopped);
            }
            if host == MUSICBRAINZ {
                self.quiet.insert(host, Instant::now() + self.waits.musicbrainz);
            }
            if service(host) == WIKIDATA {
                self.lately.push_back(Instant::now());
                if self.lately.len() > self.waits.wikimedia.0 {
                    self.lately.pop_front();
                }
            }
            let answer = self.transport.get(&url).map_err(|_| Fail::Unreachable)?;
            let busy = match answer.status {
                200 if service(host) == WIKIDATA => match refusal(&answer) {
                    Some(Refusal::Busy) => self.waits.search_busy,
                    Some(Refusal::Limit) => self.waits.busy,
                    None => return self.answered(host, answer),
                },
                200 => return self.answered(host, answer),
                301 | 302 | 303 | 307 | 308 => {
                    hops += 1;
                    let next = answer.location.as_deref().and_then(|to| resolve(host, to));
                    url = next.filter(|_| hops <= REDIRECTS).ok_or(Fail::Unreachable)?;
                    continue;
                }
                429 | 503 => self.waits.busy,
                status => return Err(Fail::Status(status)),
            };
            let wait = answer.retry_after.as_deref().map_or(busy, retry_after);
            let turns = self.turns.entry(service(host)).or_default();
            *turns += 1;
            // Longer each time, and never shorter than it says.
            let wait = wait * *turns;
            self.quiet.insert(service(host), Instant::now() + wait);
            if *turns < TURNS {
                return Err(Fail::Busy);
            }
            *turns = 0;
            return Err(Fail::Later(wait));
        }
    }

    fn answered(&mut self, host: &'static str, answer: Answer) -> Result<Answer, Fail> {
        self.turns.remove(service(host));
        Ok(answer)
    }
}

enum Refusal {
    Busy,
    Limit,
}

/// Wikidata and Commons say "later" with status 200 too, and then in the answer.
fn refusal(answer: &Answer) -> Option<Refusal> {
    let json: Value = serde_json::from_slice(&answer.body).ok()?;
    match json["error"]["code"].as_str()? {
        "maxlag" | "readonly" | "cirrussearch-too-busy-error" => Some(Refusal::Busy),
        "ratelimited" => Some(Refusal::Limit),
        _ => None,
    }
}

/// Seconds. A date is rare, and an hour is late enough for it.
fn retry_after(words: &str) -> Duration {
    let seconds = words.trim().parse().unwrap_or(3600u64);
    Duration::from_secs(seconds.min(24 * 3600))
}

fn allowed_host(url: &str) -> Option<&'static str> {
    let rest = url.strip_prefix("https://")?;
    let host = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
    HOSTS.into_iter().find(|h| *h == host)
}

fn resolve(host: &str, to: &str) -> Option<String> {
    if let Some(rest) = to.strip_prefix("//") {
        return Some(format!("https://{rest}"));
    }
    if to.starts_with('/') {
        return Some(format!("https://{host}{to}"));
    }
    to.starts_with("https://").then(|| to.to_owned())
}

const PLAIN: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'.').remove(b'_').remove(b'~');

fn encode(s: &str) -> String {
    utf8_percent_encode(s, PLAIN).to_string()
}

fn json(answer: &Answer) -> Result<Value, Fail> {
    serde_json::from_slice(&answer.body).map_err(|_| Fail::Unreachable)
}

/// A MusicBrainz ID as it is written in Wikidata, if it is one.
pub(super) fn mbid(s: &str) -> Option<String> {
    let s = s.trim().to_ascii_lowercase();
    let right = s.len() == 36
        && s.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        });
    right.then_some(s)
}

/// Which picture the artist with this ID has. The picture of an item is its statement
/// P18 of the best rank, or a logo or a flag if it has none, so P18 is asked for.
/// `maxlag` lets everybody who waits for an answer go first.
pub(super) fn image_url(id: &str) -> String {
    let search = encode(&format!("haswbstatement:P434={id} haswbstatement:P18"));
    format!(
        "https://{WIKIDATA}/w/api.php?action=query&format=json&formatversion=2&maxlag=5&generator=search\
         &gsrlimit=3&gsrsearch={search}&prop=pageimages&piprop=name"
    )
}

/// The name of the picture's file. `None` if there is none, or if several items have
/// this ID and not the same picture, since then nobody knows which is the artist.
pub(super) fn read_image(answer: &Answer) -> Result<Option<String>, Fail> {
    let json = json(answer)?;
    let Some(pages) = json["query"]["pages"].as_array() else {
        // Nothing found has no pages at all. A search that was cut short says so.
        let none = json["batchcomplete"] == true && json.get("error").is_none() && json["warnings"]["search"].is_null();
        return if none { Ok(None) } else { Err(Fail::Unreachable) };
    };
    let files: HashSet<&str> = pages.iter().filter_map(|p| p["pageimage"].as_str()).collect();
    Ok(if files.len() == 1 { files.into_iter().next().map(|f| f.replace('_', " ")) } else { None })
}

/// Under which ID MusicBrainz has the artist now. The old ones of artists that were
/// merged lead there.
pub(super) fn artist_url(id: &str) -> String {
    format!("https://{MUSICBRAINZ}/ws/2/artist/{id}?fmt=json")
}

pub(super) fn read_current(answer: &Answer) -> Result<String, Fail> {
    json(answer)?["id"].as_str().and_then(mbid).ok_or(Fail::Unreachable)
}

pub(super) fn record_url(artist: &str, record: &str) -> String {
    let quote = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
    let query = format!("artist:\"{}\" AND releasegroup:\"{}\"", quote(artist), quote(record));
    format!("https://{MUSICBRAINZ}/ws/2/release-group?fmt=json&limit=100&query={}", encode(&query))
}

/// The same once folded. MusicBrainz sets its apostrophes and dashes, and many tags don't.
fn same(a: &str, b: &str) -> bool {
    let plain = |s: &str| {
        let s: String = s
            .chars()
            .map(|c| match c {
                '\u{2018}' | '\u{2019}' => '\'',
                '\u{201c}' | '\u{201d}' => '"',
                '\u{2010}'..='\u{2015}' => '-',
                c => c,
            })
            .collect();
        fold(&s)
    };
    plain(a) == plain(b)
}

/// The ID of who made this record. `None` if nobody of this name did, or several.
pub(super) fn read_artist(answer: &Answer, artist: &str, record: &str) -> Result<Option<String>, Fail> {
    let json = json(answer)?;
    let hits = json["release-groups"].as_array().ok_or(Fail::Unreachable)?;
    let mut ids: HashSet<String> = HashSet::new();
    for hit in hits {
        let Some([credit]) = hit["artist-credit"].as_array().map(Vec::as_slice) else { continue };
        let named = |v: &Value| v.as_str().is_some_and(|n| same(n, artist));
        if hit["title"].as_str().is_some_and(|t| same(t, record))
            && (named(&credit["name"]) || named(&credit["artist"]["name"]))
        {
            ids.insert(credit["artist"]["id"].as_str().and_then(mbid).ok_or(Fail::Unreachable)?);
        }
    }
    Ok(if ids.len() == 1 { ids.into_iter().next() } else { None })
}

/// A picture at Commons that can be used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Picture {
    pub url: String,
    pub credit: PhotoCredit,
}

/// About as many of `files` as fit in one question, and how many those are.
pub(super) fn files_url(files: &[String]) -> (String, usize) {
    let mut url = format!(
        "https://{COMMONS}/w/api.php?action=query&format=json&formatversion=2&redirects=1&prop=imageinfo\
         &iiprop=url%7Cextmetadata%7Cmime%7Csize&iiurlwidth=500&iiextmetadatafilter=Artist%7CLicenseShortName&titles="
    );
    let mut n = 0;
    for file in files.iter().take(FILES_AT_ONCE) {
        let title = encode(&format!("File:{file}"));
        if n > 0 && url.len() + title.len() > LONGEST_URL {
            break;
        }
        if n > 0 {
            url.push_str("%7C");
        }
        url.push_str(&title);
        n += 1;
    }
    (url, n)
}

/// What there is about each of `files`: `None` for one that cannot be used. One that
/// the answer leaves for a second question is not in it.
pub(super) fn read_files(answer: &Answer, files: &[String]) -> Result<HashMap<String, Option<Picture>>, Fail> {
    let json = json(answer)?;
    let query = &json["query"];
    let pages = query["pages"].as_array().ok_or(Fail::Unreachable)?;
    let mut renamed: HashMap<&str, &str> = HashMap::new();
    for list in ["normalized", "redirects"] {
        for change in query[list].as_array().into_iter().flatten() {
            if let (Some(from), Some(to)) = (change["from"].as_str(), change["to"].as_str()) {
                renamed.insert(from, to);
            }
        }
    }
    let by_title: HashMap<&str, &Value> = pages.iter().filter_map(|p| Some((p["title"].as_str()?, p))).collect();
    let whole = json.get("continue").is_none();
    let mut found = HashMap::new();
    for file in files {
        let asked = format!("File:{file}");
        let mut title = asked.as_str();
        // Set right first, and then moved to another name.
        for _ in 0..3 {
            title = renamed.get(title).copied().unwrap_or(title);
        }
        let page = by_title.get(title);
        if let Some(info) = page.and_then(|p| p["imageinfo"].get(0)) {
            found.insert(file.clone(), picture(title, info));
        } else if whole || page.is_some_and(|p| p.get("missing").is_some()) {
            found.insert(file.clone(), None);
        }
    }
    Ok(found)
}

fn picture(title: &str, info: &Value) -> Option<Picture> {
    if !matches!(info["mime"].as_str()?, "image/jpeg" | "image/png" | "image/webp" | "image/tiff") {
        return None;
    }
    let url = info["thumburl"].as_str()?;
    // The same files under a name that is not among the four.
    let url = url.replacen("https://thumb.wikimedia.org/", &format!("https://{UPLOAD}/"), 1);
    allowed_host(&url)?;
    let words = |name: &str| plain(info["extmetadata"][name]["value"].as_str().unwrap_or_default());
    // Without a licence nobody can say how it may be shown.
    let licence = Some(words("LicenseShortName")).filter(|l| !l.is_empty())?;
    let author = Some(words("Artist")).filter(|a| !a.is_empty()).unwrap_or_else(|| "Unknown author".into());
    // It is opened when pressed, so it has to be the page it says it is.
    let page = info["descriptionurl"].as_str().filter(|p| allowed_host(p) == Some(COMMONS)).map(str::to_owned);
    let page = page.unwrap_or_else(|| format!("https://{COMMONS}/wiki/{}", encode(&title.replace(' ', "_"))));
    Some(Picture { url, credit: PhotoCredit { author: author.into(), licence: licence.into(), page: page.into() } })
}

/// The longest author that is kept, in letters. Some are a paragraph.
const AUTHOR: usize = 120;

/// The words of a piece of HTML in one line, without what it hides.
fn plain(html: &str) -> String {
    let mut words = String::new();
    // The element that is left out until it ends, and how deep in others of its kind.
    let mut hidden: Option<(String, usize)> = None;
    let mut rest = html;
    while let Some(c) = rest.chars().next() {
        if c == '<' {
            let end = rest.find('>').map_or(rest.len(), |i| i + 1);
            let tag = rest[1..end].trim_end_matches('>').to_ascii_lowercase();
            rest = &rest[end..];
            let closes = tag.starts_with('/');
            let name: String = tag.trim_start_matches('/').chars().take_while(char::is_ascii_alphanumeric).collect();
            match &mut hidden {
                Some((of, depth)) if *of == name && !tag.ends_with('/') => {
                    *depth = if closes { *depth - 1 } else { *depth + 1 };
                    if *depth == 0 {
                        hidden = None;
                    }
                }
                Some(_) => {}
                None => {
                    let unseen = matches!(name.as_str(), "style" | "script")
                        || tag.split_whitespace().collect::<String>().contains("display:none");
                    if unseen && !closes && !tag.ends_with('/') {
                        hidden = Some((name, 1));
                    } else if matches!(name.as_str(), "br" | "p" | "div" | "li" | "td" | "tr") {
                        words.push(' ');
                    }
                }
            }
            continue;
        }
        let (c, len) = if c == '&' { entity(rest) } else { (c, c.len_utf8()) };
        if hidden.is_none() && !unseen(c) {
            words.push(c);
        }
        rest = &rest[len..];
    }
    let line = words.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(AUTHOR) {
        Some((cut, _)) => format!("{}…", line[..cut].trim_end()),
        None => line,
    }
}

/// Whether nobody sees `c`, and it is no space either. Some of these turn the direction of
/// what stands behind them, which is ours.
fn unseen(c: char) -> bool {
    (c.is_control() && !c.is_whitespace()) || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// The letter that `s`, which starts with `&`, stands for, and how long it is written.
fn entity(s: &str) -> (char, usize) {
    let Some(end) = s.bytes().take(12).position(|b| b == b';') else { return ('&', 1) };
    let name = &s[1..end];
    let letter = match name {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some(' '),
        _ => name.strip_prefix('#').and_then(|n| {
            let code = match n.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16),
                None => n.parse(),
            };
            char::from_u32(code.ok()?).filter(|c| !c.is_control())
        }),
    };
    letter.map_or(('&', 1), |c| (c, end + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(body: &str) -> Answer {
        Answer { status: 200, body: body.into(), ..Default::default() }
    }

    macro_rules! recorded {
        ($name:literal) => {
            answer(include_str!(concat!("../../tests/fixtures/photos/", $name)))
        };
    }

    const HALE: &str = "11111111-1111-4111-8111-111111111111";

    #[test]
    fn a_web_page_in_place_of_an_answer_is_not_nothing() {
        let page = recorded!("portal.html");
        assert_eq!(read_image(&page), Err(Fail::Unreachable));
        assert_eq!(read_artist(&page, "a", "b"), Err(Fail::Unreachable));
        assert_eq!(read_files(&page, &["a".into()]), Err(Fail::Unreachable));
        // JSON, but about something else.
        for other in [r#"{"error":{"code":"internal_api_error"}}"#, "{}", "[]"] {
            assert_eq!(read_image(&answer(other)), Err(Fail::Unreachable), "{other}");
        }
        assert_eq!(read_current(&answer("{}")), Err(Fail::Unreachable));
    }

    #[test]
    fn reads_which_picture_an_id_has() {
        let file = |a: &Answer| read_image(a).unwrap();
        assert_eq!(file(&recorded!("wikidata.json")).as_deref(), Some("Björk at Cannes.jpg"));
        assert_eq!(file(&recorded!("wikidata-empty.json")), None);
        // Several items with one ID.
        let items = |a: &str, b: &str| {
            answer(&format!(r#"{{"batchcomplete":true,"query":{{"pages":[{{"title":"Q1"{a}}},{{"title":"Q2"{b}}}]}}}}"#))
        };
        let (one, other) = (r#","pageimage":"A_b.jpg""#, r#","pageimage":"C.jpg""#);
        assert_eq!(file(&items(one, one)).as_deref(), Some("A b.jpg"));
        assert_eq!(file(&items(one, "")).as_deref(), Some("A b.jpg"), "the second has none");
        assert_eq!(file(&items(one, other)), None, "which is the artist?");
        assert_eq!(file(&items("", "")), None);
        // A search that gave up half-way.
        let cut = answer(r#"{"batchcomplete":true,"warnings":{"search":{"warnings":"timed out"}}}"#);
        assert_eq!(read_image(&cut), Err(Fail::Unreachable));
    }

    #[test]
    fn an_answer_that_says_later_is_asked_again() {
        let url = image_url(HALE);
        let after = |mut a: Answer, status, secs: Option<&str>| {
            a.status = status;
            a.retry_after = secs.map(Into::into);
            a
        };
        let limit = || answer(r#"{"error":{"code":"ratelimited","info":"x"}}"#);
        for (no, least) in [
            (after(recorded!("wikidata-maxlag.json"), 200, Some("7")), 7),
            (after(recorded!("wikidata-maxlag.json"), 503, Some("7")), 7),
            (recorded!("wikidata-busy.json"), 5),
            (limit(), 60),
            (after(limit(), 429, Some("9")), 9),
        ] {
            let (got, urls, rests) = asked(vec![no.clone(), recorded!("wikidata.json")], &url);
            assert!(got.is_ok() && urls.len() == 2);
            assert!(rests.len() == 1 && rests[0] > Duration::from_secs(least - 1), "{rests:?}");
            let (got, urls, _) = asked(vec![no; 9], &url);
            // Fewer if it is to be left alone for minutes.
            assert!(matches!(got, Err(Fail::Later(_))) && (2..=TURNS as usize).contains(&urls.len()));
        }
    }

    #[test]
    fn wikidata_and_commons_share_one_limit() {
        let script = Arc::new(Script(std::sync::Mutex::new((vec![answer("{}"); 20], Vec::new()))));
        let waits = Waits { wikimedia: (3, Duration::from_millis(400)), apart: Duration::from_millis(20), ..Default::default() };
        let mut web = Web::new(script, waits);
        let mut at = Vec::new();
        for i in 0..7 {
            let url = if i % 2 == 0 { image_url(HALE) } else { files_url(&["a".into()]).0 };
            web.get(&url, &|d| {
                std::thread::sleep(d);
                true
            })
            .unwrap();
            at.push(Instant::now());
        }
        assert!(at.windows(2).all(|t| t[1] - t[0] >= Duration::from_millis(15)), "{at:?}");
        assert!(at.windows(4).all(|t| t[3] - t[0] >= Duration::from_millis(390)), "{at:?}");
        assert!(web.musicbrainz_is_sooner());
    }

    #[test]
    fn a_name_counts_only_with_the_record_and_for_one_artist() {
        let hits = recorded!("musicbrainz.json");
        assert_eq!(read_artist(&hits, "mira hale", "Don't Look").unwrap().as_deref(), Some(HALE), "set apostrophe");
        assert_eq!(read_artist(&hits, "Mira Hale", "Best Of").unwrap(), None, "two artists of one name have one");
        assert_eq!(read_artist(&hits, "Mira Hale", "Together").unwrap(), None, "made with somebody else");
        assert_eq!(read_artist(&hits, "Mira Hal", "Don't Look").unwrap(), None);
        assert_eq!(read_artist(&hits, "Mira Hale", "Look").unwrap(), None);
        assert_eq!(read_artist(&answer("{\"release-groups\":[]}"), "a", "b").unwrap(), None);
    }

    #[test]
    fn reads_the_picture_and_who_made_it() {
        let files: Vec<String> =
            ["Mira Hale på scenen.jpg", "Bell logo.svg", "Gone.jpg", "Old name.jpg", "Free.jpg"].map(String::from).into();
        let found = read_files(&recorded!("commons.json"), &files).unwrap();
        assert_eq!(found.len(), 5);
        let hale = found["Mira Hale på scenen.jpg"].as_ref().unwrap();
        assert_eq!(&*hale.credit.author, "Ana & Bo Maker");
        assert_eq!(&*hale.credit.licence, "CC BY-SA 4.0");
        assert_eq!(&*hale.credit.page, "https://commons.wikimedia.org/wiki/File:Mira_Hale.jpg");
        assert_eq!(hale.url, "https://upload.wikimedia.org/commons/thumb/1/500px-Mira_Hale.jpg?u=1");
        assert_eq!(found["Bell logo.svg"], None, "a drawing");
        assert_eq!(found["Gone.jpg"], None);
        assert_eq!(found["Free.jpg"], None, "without a licence");
        let moved = found["Old name.jpg"].as_ref().unwrap();
        assert_eq!(&*moved.credit.author, "Unknown author");
        assert_eq!(&*moved.credit.page, "https://commons.wikimedia.org/wiki/File%3ANew_name.jpg", "not where it said");
    }

    #[test]
    fn what_the_answer_leaves_for_later_is_not_nothing() {
        let part = answer(r#"{"continue":{"iistart":"x"},"query":{"pages":[{"title":"File:A.jpg"},{"title":"File:B.jpg","missing":true}]}}"#);
        let found = read_files(&part, &["A.jpg".into(), "B.jpg".into()]).unwrap();
        assert!(!found.contains_key("A.jpg") && found["B.jpg"].is_none());
    }

    #[test]
    fn html_becomes_one_line_of_words() {
        assert_eq!(plain("<a href=\"x\">Ana</a>&#160;&amp; <b>Bo</b><br/>Maker"), "Ana & Bo Maker");
        assert_eq!(plain("Unknown<span style=\"display: none;\"><span>x</span>Unknown</span> author"), "Unknown author");
        assert_eq!(plain("<style>.a{}</style>Å &unknown; & <i"), "Å &unknown; &");
        assert_eq!(plain("&#x41;&#0;&#x110000;"), "A&#0;&#x110000;");
        assert_eq!(plain(&"å".repeat(200)).chars().count(), AUTHOR + 1);
        // Nothing that turns the words behind it round, or that nobody sees.
        assert_eq!(plain("Ana\u{202e}, &#x202E;&#8294;Bo\u{7}\u{2069}\nMaker"), "Ana, Bo Maker");
    }

    #[test]
    fn a_question_is_not_too_long_and_holds_no_more_than_was_asked() {
        let (url, n) = files_url(&vec!["Ж".repeat(100); 50]);
        assert!((1..50).contains(&n) && url.len() <= LONGEST_URL, "{n} in {}", url.len());
        assert_eq!(files_url(&vec!["a".into(); 80]).1, FILES_AT_ONCE);
        assert!(image_url(HALE).contains(&format!("gsrsearch=haswbstatement%3AP434%3D{HALE}%20haswbstatement%3AP18&")));
        assert!(record_url("A \"B\" \\", "&x=1").contains("%5C%22B%5C%22"));
        for no in ["", "x", "11111111-1111-4111-8111-11111111111\"", "11111111-1111-4111-8111-111111111111 }"] {
            assert_eq!(mbid(no), None);
        }
        assert_eq!(mbid(&HALE.to_uppercase()).as_deref(), Some(HALE));
    }

    #[test]
    fn only_four_hosts_and_only_over_https() {
        for yes in ["https://musicbrainz.org/ws", "https://upload.wikimedia.org?x"] {
            assert!(allowed_host(yes).is_some(), "{yes}");
        }
        for no in [
            "http://musicbrainz.org/",
            "https://query.wikidata.org/sparql",
            "https://musicbrainz.org.evil.example/",
            "https://musicbrainz.org@evil.example/",
            "https://musicbrainz.org:81/",
            "https://evil.example/musicbrainz.org",
            "https://upload.wikimedia.org\\@evil.example/",
        ] {
            assert!(allowed_host(no).is_none(), "{no}");
        }
        assert_eq!(resolve(UPLOAD, "/a").as_deref(), Some("https://upload.wikimedia.org/a"));
        assert_eq!(resolve(UPLOAD, "//evil.example/a").and_then(|u| allowed_host(&u)), None);
        assert_eq!(resolve(UPLOAD, "http://upload.wikimedia.org/a"), None);
    }

    /// Answers one after the other, and what was asked.
    struct Script(std::sync::Mutex<(Vec<Answer>, Vec<String>)>);

    impl Transport for Script {
        fn get(&self, url: &str) -> Result<Answer, String> {
            let mut s = self.0.lock().unwrap();
            s.1.push(url.to_owned());
            if s.0.is_empty() { Err("nothing left".into()) } else { Ok(s.0.remove(0)) }
        }
    }

    fn asked(answers: Vec<Answer>, url: &str) -> (Result<Answer, Fail>, Vec<String>, Vec<Duration>) {
        let script = Arc::new(Script(std::sync::Mutex::new((answers, Vec::new()))));
        let mut web = Web::new(script.clone(), Waits::default());
        let rests = std::cell::RefCell::new(Vec::new());
        let rest = |d| {
            rests.borrow_mut().push(d);
            true
        };
        let got = loop {
            match web.get(url, &rest) {
                Err(Fail::Busy) => {}
                got => break got,
            }
        };
        let urls = std::mem::take(&mut script.0.lock().unwrap().1);
        (got, urls, rests.into_inner())
    }

    #[test]
    fn a_redirect_is_followed_to_the_four_hosts_only() {
        let to = |l: &str| Answer { status: 302, location: Some(l.into()), ..Default::default() };
        let start = "https://upload.wikimedia.org/a";
        let (got, urls, _) = asked(vec![to("/b"), answer("x")], start);
        assert_eq!((got.unwrap().body, urls.len()), (b"x".to_vec(), 2));
        for bad in ["https://evil.example/", "http://upload.wikimedia.org/b", "b"] {
            let (got, urls, _) = asked(vec![to(bad), answer("x")], start);
            assert_eq!((got.unwrap_err(), urls.len()), (Fail::Unreachable, 1), "{bad}");
        }
        let (got, urls, _) = asked(vec![to("/a"); 9], start);
        assert_eq!((got.unwrap_err(), urls.len()), (Fail::Unreachable, REDIRECTS + 1));
    }

    #[test]
    fn a_busy_server_is_left_alone_for_as_long_as_it_says() {
        let busy = |after: Option<&str>| Answer { status: 429, retry_after: after.map(Into::into), ..Default::default() };
        let url = "https://commons.wikimedia.org/a";
        let near = |d: Duration, secs: u64| d <= Duration::from_secs(secs) && d > Duration::from_secs(secs - 1);
        let (got, urls, rests) = asked(vec![busy(Some("7")), busy(None), answer("x")], url);
        assert!(got.is_ok() && urls.len() == 3);
        assert!(rests.len() == 2 && near(rests[0], 7) && near(rests[1], 120), "{rests:?}");
        // Too long to sit through: it is for later, and nothing is asked until then.
        let (got, urls, rests) = asked(vec![busy(Some("900")), answer("x")], url);
        assert!(matches!(got, Err(Fail::Later(d)) if near(d, 900)));
        assert!(urls.len() == 1 && rests.is_empty());
        let (got, urls, _) = asked(vec![busy(Some("1")); 9], url);
        assert!(matches!(got, Err(Fail::Later(_))) && urls.len() == TURNS as usize);
    }

    #[test]
    fn musicbrainz_is_asked_once_a_second_at_most() {
        let script = Arc::new(Script(std::sync::Mutex::new((vec![answer("x"); 2], Vec::new()))));
        let mut web = Web::new(script, Waits::default());
        let url = record_url("a", "b");
        web.get(&url, &|_| panic!("the first need not wait")).unwrap();
        let rested = std::cell::Cell::new(Duration::ZERO);
        web.get(&url, &|d| {
            rested.set(d);
            true
        })
        .unwrap();
        assert!(rested.get() > Duration::from_millis(1000), "{:?}", rested.get());
    }
}
