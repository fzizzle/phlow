use std::fmt;
use std::fs::File;
use std::io::{BufReader, Read, Seek};
use std::path::Path;

use lofty::config::{ParseOptions, ParsingMode};
use lofty::error::FileParseError;
use lofty::file::{AudioFile, FileType, TaggedFileExt};
use lofty::picture::{Picture, PictureType};
use lofty::probe::Probe;
use lofty::tag::items::Timestamp;
use lofty::tag::{Accessor, ItemKey, Tag};

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum AudioFormat {
    Mp3,
    Flac,
    Ogg,
    Opus,
    M4a,
    Wav,
    Other,
}

impl AudioFormat {
    pub fn as_str(&self) -> &'static str {
        match self {
            AudioFormat::Mp3 => "mp3",
            AudioFormat::Flac => "flac",
            AudioFormat::Ogg => "ogg",
            AudioFormat::Opus => "opus",
            AudioFormat::M4a => "m4a",
            AudioFormat::Wav => "wav",
            AudioFormat::Other => "other",
        }
    }
}

#[derive(Debug)]
pub enum TagError {
    Io(std::io::Error),
    Parse(FileParseError),
}

impl fmt::Display for TagError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TagError::Io(e) => write!(f, "tag I/O error: {e}"),
            // Probe::open wraps file access errors in a generic parse error.
            // Keep the OS cause so Import can distinguish permissions from bad tags.
            TagError::Parse(e) => match std::error::Error::source(e).and_then(|s| s.downcast_ref::<std::io::Error>()) {
                Some(io) => write!(f, "tag I/O error: {io}"),
                None => write!(f, "tag parse error: {e}"),
            },
        }
    }
}

impl TagError {
    /// Whether it was the system that could not read the file: its drive may be gone.
    /// What is wrong in the file itself has no such number.
    pub(crate) fn is_of_the_system(&self) -> bool {
        let mut why: Option<&(dyn std::error::Error + 'static)> = Some(self);
        while let Some(e) = why {
            let of_it = |e: &std::io::Error| e.raw_os_error().is_some() || e.kind() == std::io::ErrorKind::TimedOut;
            if e.downcast_ref::<std::io::Error>().is_some_and(of_it) {
                return true;
            }
            why = e.source();
        }
        false
    }
}

impl std::error::Error for TagError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            TagError::Io(e) => Some(e),
            TagError::Parse(e) => Some(e),
        }
    }
}

impl From<std::io::Error> for TagError {
    fn from(e: std::io::Error) -> Self {
        TagError::Io(e)
    }
}

impl From<FileParseError> for TagError {
    fn from(e: FileParseError) -> Self {
        TagError::Parse(e)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TagRecord {
    pub title: Option<String>,
    pub artists: Vec<String>,
    pub album: Option<String>,
    pub album_artist: Option<String>,
    pub artist_sort: Option<String>,
    pub album_artist_sort: Option<String>,
    pub artist_mbids: Vec<String>,
    pub album_artist_mbids: Vec<String>,
    pub composer: Option<String>,
    pub compilation: bool,
    pub track_no: Option<u32>,
    pub disc_no: Option<u32>,
    pub year: Option<i32>,
    pub original_year: Option<i32>,
    pub genre: Option<String>,
    pub mb_release_id: Option<String>,
    pub mb_recording_id: Option<String>,
    pub mb_release_track_id: Option<String>,
    pub rg_track_gain: Option<f32>,
    pub rg_track_peak: Option<f32>,
    pub rg_album_gain: Option<f32>,
    pub rg_album_peak: Option<f32>,
    /// Duration in milliseconds from container/header properties.
    /// MP3 durations from tags include encoder delay and padding; the decoder's trimmed length is authoritative.
    pub duration_ms: u64,
    pub sample_rate: u32,
    pub bitrate_kbps: u32,
    pub format: AudioFormat,
}

/// Reads metadata tags and audio properties from `path` without decoding embedded pictures.
pub fn read_tags(path: &Path) -> Result<TagRecord, TagError> {
    read_tags_from(path, File::open(path)?)
}

/// The same from `file`, which was opened at `path`.
pub(crate) fn read_tags_from(path: &Path, file: impl Read + Seek) -> Result<TagRecord, TagError> {
    let options = ParseOptions::new().read_cover_art(false);
    let tagged = probe(path, file)
        .options(options)
        .guess_file_type()?
        .read()?;

    let props = tagged.properties();
    let format = map_format(tagged.file_type());
    let duration_ms = u64::try_from(props.duration().as_millis()).unwrap_or(u64::MAX);
    let sample_rate = props.sample_rate().unwrap_or(0);
    let bitrate_kbps = props
        .audio_bitrate()
        .or_else(|| props.overall_bitrate())
        .unwrap_or(0);

    let tag = tagged.primary_tag().or_else(|| tagged.first_tag());

    let mut rec = TagRecord {
        title: None,
        artists: Vec::new(),
        album: None,
        album_artist: None,
        artist_sort: None,
        album_artist_sort: None,
        artist_mbids: Vec::new(),
        album_artist_mbids: Vec::new(),
        composer: None,
        compilation: false,
        track_no: None,
        disc_no: None,
        year: None,
        original_year: None,
        genre: None,
        mb_release_id: None,
        mb_recording_id: None,
        mb_release_track_id: None,
        rg_track_gain: None,
        rg_track_peak: None,
        rg_album_gain: None,
        rg_album_peak: None,
        duration_ms,
        sample_rate,
        bitrate_kbps,
        format,
    };

    if let Some(tag) = tag {
        rec.title = non_empty(tag.title().as_deref());
        rec.artists = read_artists(tag);
        rec.album = non_empty(tag.album().as_deref());
        rec.album_artist = non_empty(tag.get_string(ItemKey::AlbumArtist));
        rec.artist_sort = non_empty(tag.get_string(ItemKey::TrackArtistSortOrder));
        rec.album_artist_sort = non_empty(tag.get_string(ItemKey::AlbumArtistSortOrder));
        rec.artist_mbids = parse_multi_values(tag.get_strings(ItemKey::MusicBrainzArtistId));
        rec.album_artist_mbids =
            parse_multi_values(tag.get_strings(ItemKey::MusicBrainzReleaseArtistId));
        rec.composer = read_composer(tag);
        rec.compilation = parse_compilation(tag);
        rec.track_no = tag
            .track()
            .or_else(|| tag.get_string(ItemKey::TrackNumber).and_then(parse_number_or_pair));
        rec.disc_no = tag
            .disk()
            .or_else(|| tag.get_string(ItemKey::DiscNumber).and_then(parse_number_or_pair));
        rec.year = tag.date().map(|ts| i32::from(ts.year)).or_else(|| {
            tag.get_string(ItemKey::RecordingDate)
                .or_else(|| tag.get_string(ItemKey::Year))
                .or_else(|| tag.get_string(ItemKey::ReleaseDate))
                .and_then(parse_year)
        });
        rec.original_year = tag
            .get_string(ItemKey::OriginalReleaseDate)
            .and_then(parse_year);
        rec.genre = non_empty(tag.genre().as_deref());
        rec.mb_release_id = non_empty(tag.get_string(ItemKey::MusicBrainzReleaseId));
        // lofty 0.26 maps ID3v2 UFID frames with owner "http://musicbrainz.org" as well as
        // Vorbis/APE MUSICBRAINZ_TRACKID and MP4 MusicBrainz Track Id to MusicBrainzRecordingId.
        rec.mb_recording_id = non_empty(tag.get_string(ItemKey::MusicBrainzRecordingId));
        rec.mb_release_track_id = non_empty(tag.get_string(ItemKey::MusicBrainzTrackId));
        rec.rg_track_gain = tag
            .get_string(ItemKey::ReplayGainTrackGain)
            .and_then(parse_replaygain_gain);
        rec.rg_track_peak = tag
            .get_string(ItemKey::ReplayGainTrackPeak)
            .and_then(parse_replaygain_peak);
        rec.rg_album_gain = tag
            .get_string(ItemKey::ReplayGainAlbumGain)
            .and_then(parse_replaygain_gain);
        rec.rg_album_peak = tag
            .get_string(ItemKey::ReplayGainAlbumPeak)
            .and_then(parse_replaygain_peak);
    }

    Ok(rec)
}

/// Reads the embedded front cover bytes from `path`, falling back to the first embedded picture.
pub fn read_front_cover(path: &Path) -> Result<Option<Vec<u8>>, TagError> {
    read_front_cover_from(path, File::open(path)?)
}

/// The same from `file`, which was opened at `path`.
pub(crate) fn read_front_cover_from(path: &Path, file: impl Read + Seek) -> Result<Option<Vec<u8>>, TagError> {
    let tagged = probe(path, file).options(ParseOptions::new().read_properties(false)).guess_file_type()?.read()?;

    let primary = tagged.primary_tag();
    let cover: Option<&Picture> = primary
        .and_then(|t| t.get_picture_type(PictureType::CoverFront))
        .or_else(|| {
            tagged
                .tags()
                .iter()
                .find_map(|t| t.get_picture_type(PictureType::CoverFront))
        })
        .or_else(|| primary.and_then(|t| t.pictures().first()))
        .or_else(|| tagged.tags().iter().find_map(|t| t.pictures().first()));

    Ok(cover.map(|pic| pic.data().to_vec()))
}

fn probe<F: Read + Seek>(path: &Path, file: F) -> Probe<BufReader<F>> {
    let file = BufReader::new(file);
    match FileType::from_path(path) {
        Some(called) => Probe::with_file_type(file, called),
        None => Probe::new(file),
    }
}

fn map_format(ft: FileType) -> AudioFormat {
    match ft {
        FileType::Mpeg => AudioFormat::Mp3,
        FileType::Flac => AudioFormat::Flac,
        FileType::Vorbis => AudioFormat::Ogg,
        FileType::Opus => AudioFormat::Opus,
        FileType::Mp4 => AudioFormat::M4a,
        FileType::Wav => AudioFormat::Wav,
        _ => AudioFormat::Other,
    }
}

fn non_empty(s: Option<&str>) -> Option<String> {
    s.map(str::trim)
        .filter(|v| !v.is_empty())
        .map(ToOwned::to_owned)
}

fn read_artists(tag: &Tag) -> Vec<String> {
    let dedicated = parse_multi_values(tag.get_strings(ItemKey::TrackArtists));
    if !dedicated.is_empty() {
        return dedicated;
    }
    parse_multi_values(tag.get_strings(ItemKey::TrackArtist))
}

fn parse_multi_values<'a>(iter: impl Iterator<Item = &'a str>) -> Vec<String> {
    let raw: Vec<&str> = iter.map(str::trim).filter(|s| !s.is_empty()).collect();
    if raw.len() != 1 {
        return raw.into_iter().map(ToOwned::to_owned).collect();
    }

    let only = raw[0];
    if only.contains("; ") {
        only.split("; ")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .collect()
    } else {
        vec![only.to_owned()]
    }
}

fn read_composer(tag: &Tag) -> Option<String> {
    let values: Vec<&str> = tag
        .get_strings(ItemKey::Composer)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if values.is_empty() {
        None
    } else {
        Some(values.join("; "))
    }
}

fn parse_compilation(tag: &Tag) -> bool {
    tag.get_string(ItemKey::FlagCompilation).is_some_and(|s| {
        matches!(
            s.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes"
        )
    })
}

fn parse_number_or_pair(s: &str) -> Option<u32> {
    let head = s.split('/').next()?.trim();
    head.parse::<u32>().ok()
}

fn parse_year(s: &str) -> Option<i32> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(Some(ts)) = Timestamp::parse(&mut trimmed.as_bytes(), ParsingMode::Relaxed) {
        return Some(i32::from(ts.year));
    }
    let prefix: String = trimmed.chars().take(4).collect();
    if prefix.len() == 4 && prefix.chars().all(|c| c.is_ascii_digit()) {
        return prefix.parse::<i32>().ok();
    }
    None
}

fn parse_replaygain_gain(s: &str) -> Option<f32> {
    let trimmed = s.trim();
    let lower = trimmed.to_ascii_lowercase();
    let num = if lower.ends_with("db") {
        trimmed[..trimmed.len() - 2].trim()
    } else {
        trimmed
    };
    num.parse::<f32>().ok().filter(|v| v.is_finite())
}

fn parse_replaygain_peak(s: &str) -> Option<f32> {
    s.trim().parse::<f32>().ok().filter(|v| v.is_finite())
}
