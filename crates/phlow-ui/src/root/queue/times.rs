//! When queued songs start and when the last one ends, as sums of their lengths
//! and in the words of a clock on the wall.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

const DAY: u64 = 24 * 3600;
/// From here on a weekday would not say which week.
const FAR: Duration = Duration::from_secs(6 * DAY);
/// What the clock at the end of a song may be off before it is set again.
const SLACK: Duration = Duration::from_millis(1_500);

/// The songs to come, counted from the end of the one that plays.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Ahead {
    /// Where each starts, and at last where they all are over.
    at: Vec<u64>,
    /// The first song whose length nobody knows: what is after it is a guess.
    unknown: Option<usize>,
}

impl Ahead {
    /// From the length of each in milliseconds, of which 0 is not known.
    pub(super) fn new(lengths: impl IntoIterator<Item = u64>) -> Self {
        let (mut at, mut unknown) = (vec![0], None);
        for (i, ms) in lengths.into_iter().enumerate() {
            if ms == 0 && unknown.is_none() {
                unknown = Some(i);
            }
            at.push(at[i] + ms);
        }
        Self { at, unknown }
    }

    /// Where the `i`th starts, and whether that is certain.
    pub(super) fn start(&self, i: usize) -> (u64, bool) {
        let i = i.min(self.at.len() - 1);
        (self.at[i], self.unknown.is_none_or(|u| i <= u))
    }

    pub(super) fn total(&self) -> (u64, bool) {
        self.start(self.at.len() - 1)
    }

    /// Where the `from`th would start if it stood in the gap over the `gap`th.
    pub(super) fn moved(&self, from: usize, gap: usize) -> (u64, bool) {
        let (at, sure) = self.start(gap);
        if gap <= from {
            return (at, sure);
        }
        let own = self.start(from + 1).0 - self.start(from).0;
        (at - own, sure)
    }
}

/// `before` while it is as good as `now`: a time that is worked out anew in
/// every frame must not go back and forth between two minutes.
pub(super) fn steady(before: Option<SystemTime>, now: SystemTime) -> SystemTime {
    let off = |a: SystemTime| a.duration_since(now).unwrap_or_else(|e| e.duration());
    before.filter(|b| off(*b) < SLACK).unwrap_or(now)
}

/// A length in words: `4 min`, `1 h 12 min`, `3 days`.
pub(super) fn length(ms: u64) -> String {
    let minutes = (ms + 30_000) / 60_000;
    match minutes {
        0 => "under a minute".into(),
        1..60 => format!("{minutes} min"),
        m if m < 48 * 60 => match m % 60 {
            0 => format!("{} h", m / 60),
            rest => format!("{} h {rest} min", m / 60),
        },
        m => format!("{} days", (m + 720) / (24 * 60)),
    }
}

/// `at` on the clock, with the weekday if it is a day or more from `now`.
/// Nothing where that would not say when.
pub(super) fn clock(at: SystemTime, now: SystemTime) -> Option<String> {
    let far = at.duration_since(now).unwrap_or_default();
    if far >= FAR {
        return None;
    }
    let (weekday, hour, minute) = local(at)?;
    let time = format!("{hour:02}:{minute:02}");
    Some(if far.as_secs() >= DAY {
        format!("{} {time}", ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"][weekday % 7])
    } else {
        time
    })
}

/// Weekday from Sunday, hour and minute where the computer is.
fn local(at: SystemTime) -> Option<(usize, i32, i32)> {
    let seconds = at.duration_since(UNIX_EPOCH).ok()?.as_secs() as libc::time_t;
    // SAFETY: `tm` is plain numbers and a pointer that may be null, and
    // `localtime_r` only writes the one it is given.
    let tm = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&seconds, &mut tm).is_null() {
            return None;
        }
        tm
    };
    Some((tm.tm_wday as usize, tm.tm_hour, tm.tm_min))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn songs_start_where_the_ones_before_them_end() {
        let a = Ahead::new([1000, 2000, 4000]);
        assert_eq!((0..4).map(|i| a.start(i).0).collect::<Vec<_>>(), [0, 1000, 3000, 7000]);
        assert_eq!(a.total(), (7000, true));
        assert_eq!(Ahead::new([]).total(), (0, true));
    }

    #[test]
    fn after_a_song_of_unknown_length_nothing_is_certain() {
        let a = Ahead::new([1000, 0, 4000]);
        assert_eq!([0, 1, 2].map(|i| a.start(i).1), [true, true, false]);
        assert_eq!(a.total(), (5000, false));
    }

    #[test]
    fn a_song_that_moves_down_takes_its_own_length_out_of_the_way() {
        let a = Ahead::new([1000, 2000, 4000]);
        assert_eq!(a.moved(2, 0).0, 0);
        assert_eq!(a.moved(2, 1).0, 1000);
        assert_eq!(a.moved(0, 3).0, 6000);
        assert_eq!((a.moved(1, 1).0, a.moved(1, 2).0), (1000, 1000), "both are where it is");
    }

    #[test]
    fn lengths_are_said_in_few_words() {
        let said = [10_000, 240_000, 3_600_000, 4_320_000, 9 * 24 * 3_600_000].map(length);
        assert_eq!(said, ["under a minute", "4 min", "1 h", "1 h 12 min", "9 days"]);
    }

    #[test]
    fn a_clock_says_the_day_only_when_it_is_another() {
        let now = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let said = |hours: u64| clock(now + Duration::from_secs(hours * 3600), now);
        assert_eq!(said(1).unwrap().len(), 5);
        assert_eq!(said(23).unwrap().len(), 5, "past midnight too");
        assert_eq!(said(30).unwrap().len(), 9);
        assert_eq!(said(24 * 8), None);
    }

    #[test]
    fn a_time_stays_until_it_is_really_another() {
        let t = UNIX_EPOCH + Duration::from_secs(1000);
        assert_eq!(steady(Some(t), t + Duration::from_millis(400)), t);
        assert_eq!(steady(Some(t), t - Duration::from_millis(400)), t);
        let later = t + Duration::from_secs(5);
        assert_eq!((steady(Some(t), later), steady(None, later)), (later, later));
    }
}
