use crate::common;

use common::*;
use phlow_audio::{AudioCmd, AudioEvent, NullSink, Renderer, SinkMetrics, StreamClock, StreamSpec, Timing, open, spawn};
use phlow_library::TrackId;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn alpha() -> Vec<std::path::PathBuf> {
    ALPHA.map(fx).to_vec()
}

fn close(a: Instant, b: Instant, tolerance: Duration) -> bool {
    a.max(b) - a.min(b) <= tolerance
}

// ----- frame-accurate joins -------------------------------------------------------------------

#[test]
fn joins_at_the_consumed_sample() {
    let mut r = rig(false);
    r.play_alpha();
    r.consume(44_100);
    assert_eq!(r.starts(), vec![(0, 0)]);
    r.consume(1);
    assert_eq!(r.starts(), vec![(0, 0), (1, 44_100)]);
    r.consume(88_199);
    assert_eq!(r.starts(), vec![(0, 0), (1, 44_100), (2, 88_200)]);
    assert_eq!(r.samples(), reference());
    let s = r.wait_stopped();
    assert_eq!((s.playing, s.position_ms), (false, 0));
}

#[test]
fn forced_silence_survives_user_unmute() {
    let mut r = rig(true);
    r.play_alpha();
    r.send(AudioCmd::SetMuted(false));
    r.send(AudioCmd::SetVolume(1.0));
    r.consume(1024);
    assert!(!r.samples().is_empty());
    assert!(r.samples().iter().all(|v| *v == 0.0));
}

#[test]
fn removing_prefetched_audio_changes_the_next_boundary() {
    let mut r = rig(false);
    r.play_alpha();
    r.consume(44_000);
    r.wait_staged(1);
    r.remove_and_wait(1);
    r.consume(101);
    assert_eq!(r.starts(), vec![(0, 0), (2, 44_100)]);
    // The current tail survived the cut and the third song follows it directly.
    let refs = reference();
    let got = r.samples();
    assert_eq!(got[..44_100], refs[..44_100]);
    assert_eq!(got[44_100..], refs[88_200..88_201]);
}

#[test]
fn boundary_time_comes_from_the_anchor_inside_a_block() {
    let mut r = rig(false);
    r.play_alpha();
    r.consume(44_000);
    // Two blocks; the boundary at frame 44,100 sits 100 frames into the first. The anchors are
    // five seconds old, as if the engine woke late: the time must come from the clock.
    let t0 = Instant::now() - Duration::from_secs(5);
    let t1 = t0 + frames_to_duration(200, 44_100);
    r.ctl.consume_block_at(200, t0, WAIT).unwrap();
    r.ctl.consume_block_at(200, t1, WAIT).unwrap();
    r.sync();
    assert_eq!(r.starts(), vec![(0, 0), (1, 44_100)]);
    let k1 = r.keys[1];
    let s = r.statuses().into_iter().find(|s| s.key == Some(k1)).expect("status for the second song");
    assert_eq!(s.position_ms, 0);
    let expect = t0 + frames_to_duration(100, 44_100);
    assert!(close(s.at, expect, Duration::from_micros(2)), "boundary at {:?}, expected {:?}", s.at, expect);
}

#[test]
fn matching_rate_flac_joins_gaplessly() {
    let mut r = rig(false);
    let paths = vec![fx("Beta/Two CD1/01.flac"), fx("Beta/Two CD2/01.flac")];
    r.queue(&paths, 0, true);
    r.consume(48_000);
    r.consume(1);
    assert_eq!(r.starts(), vec![(0, 0), (1, 48_000)]);
    r.consume(47_999);
    assert_eq!(r.ctl.specs(), vec![StreamSpec { rate: 48_000, channels: 1 }]);
    assert_eq!(r.samples(), reference_of(&paths));
}

#[test]
fn a_rate_change_drains_and_starts_a_fresh_epoch() {
    let mut r = rig(false);
    let paths = vec![fx("Alpha/Fixture One/01.mp3"), fx("Beta/Two CD1/01.flac")];
    r.queue(&paths, 0, true);
    r.consume(44_100);
    r.consume(1);
    assert_eq!(r.starts(), vec![(0, 0), (1, 0)], "frame indices restart in the new epoch");
    r.consume(47_999);
    assert_eq!(
        r.ctl.specs(),
        vec![StreamSpec { rate: 44_100, channels: 1 }, StreamSpec { rate: 48_000, channels: 1 }]
    );
    assert_eq!(r.samples(), reference_of(&paths));
    assert_eq!(r.ctl.metrics().frames(), 44_100 + 48_000, "metrics survive the restart");
    let s = r.wait_stopped();
    assert_eq!((s.key, s.position_ms), (Some(r.keys[1]), 0));
}

// ----- transport ------------------------------------------------------------------------------

#[test]
fn a_paused_cue_opens_no_stream() {
    let mut r = rig(false);
    r.queue(&alpha(), 1, false);
    let s = r.last_status();
    assert_eq!((s.key, s.playing, s.position_ms, s.duration_ms), (Some(r.keys[1]), false, 0, 1_000));
    assert!(r.ctl.specs().is_empty());
    r.send(AudioCmd::Play);
    assert_eq!(r.ctl.specs().len(), 1);
    r.consume(10);
    assert_eq!(r.starts(), vec![(1, 0)]);
    assert!(r.last_status().playing);
}

#[test]
fn paused_skips_stay_paused() {
    let mut r = rig(false);
    r.play_alpha();
    r.consume(1_000);
    r.send(AudioCmd::Pause);
    r.send(AudioCmd::Next);
    let s = r.last_status();
    assert_eq!((s.key, s.playing, s.position_ms), (Some(r.keys[1]), false, 0));
    assert_eq!(r.starts(), vec![(0, 0)], "no start while paused");
    r.send(AudioCmd::Play);
    r.consume(1);
    assert_eq!(r.starts(), vec![(0, 0), (1, 0)]);
}

#[test]
fn previous_restarts_above_three_seconds() {
    let dir = tempfile::tempdir().unwrap();
    let a = long_wav(dir.path(), "a.wav", 300.0, 5);
    let b = long_wav(dir.path(), "b.wav", 400.0, 5);
    let mut r = rig(false);
    r.queue(&[a, b], 1, true);
    r.consume(32_000); // 4 s
    r.send(AudioCmd::Previous);
    let s = r.last_status();
    assert_eq!((s.key, s.position_ms, s.playing), (Some(r.keys[1]), 0, true));
    r.consume(800); // 100 ms
    assert_eq!(r.starts(), vec![(1, 0), (1, 0)]);
    r.send(AudioCmd::Previous);
    assert_eq!(r.last_status().key, Some(r.keys[0]));
    r.consume(1);
    assert_eq!(r.starts().last(), Some(&(0, 0)));
}

#[test]
fn natural_end_rewinds_the_last_song_and_play_repeats_it() {
    let mut r = rig(false);
    r.queue(&[fx(ALPHA[2])], 0, true);
    r.consume(44_100);
    let s = r.wait_stopped();
    assert_eq!((s.key, s.position_ms, s.playing), (Some(r.keys[0]), 0, false));
    r.send(AudioCmd::Play);
    r.consume(1);
    assert_eq!(r.starts(), vec![(0, 0), (0, 0)]);
}

#[test]
fn removing_the_current_song_is_refused() {
    let mut r = rig(false);
    r.play_alpha();
    r.consume(100);
    r.remove_and_wait(0);
    r.consume(44_001);
    assert_eq!(r.starts(), vec![(0, 0), (1, 44_100)]);
    let queue = r
        .events
        .iter()
        .rev()
        .find_map(|e| match e {
            AudioEvent::Queue { items, .. } => Some(items.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(queue.len(), 3);
}

#[test]
fn jump_to_a_future_occurrence_starts_it() {
    let mut r = rig(false);
    r.queue(&alpha(), 0, false);
    r.send(AudioCmd::Jump(r.keys[2]));
    let s = r.last_status();
    assert_eq!((s.key, s.playing), (Some(r.keys[2]), true));
    r.consume(1);
    assert_eq!(r.starts(), vec![(2, 0)]);
}

#[test]
fn append_to_an_empty_queue_cues_the_first_item_paused() {
    let mut r = rig(false);
    let items = r.items(&alpha());
    r.send(AudioCmd::Append(items));
    let s = r.last_status();
    assert_eq!((s.key, s.playing), (Some(r.keys[0]), false));
    let cursor = r.events.iter().rev().find_map(|e| match e {
        AudioEvent::Queue { cursor, .. } => Some(*cursor),
        _ => None,
    });
    assert_eq!(cursor, Some(Some(0)));
    assert!(r.ctl.specs().is_empty());
}

#[test]
fn append_while_playing_keeps_the_cursor_and_joins_gaplessly() {
    let mut r = rig(false);
    r.queue(&[fx(ALPHA[0])], 0, true);
    r.consume(100);
    let more = r.items(&[fx(ALPHA[1])]);
    r.send(AudioCmd::Append(more));
    assert_eq!(r.last_status().key, Some(r.keys[0]));
    r.consume(44_001);
    assert_eq!(r.starts(), vec![(0, 0), (1, 44_100)]);
    let refs = reference();
    assert_eq!(r.samples(), refs[..44_101]);
}

#[test]
fn the_same_song_twice_keeps_two_distinct_occurrences() {
    let mut r = rig(false);
    r.queue(&[fx(ALPHA[0]), fx(ALPHA[0])], 0, true);
    assert_ne!(r.keys[0], r.keys[1]);
    r.consume(44_101);
    assert_eq!(r.starts(), vec![(0, 0), (1, 44_100)]);
    let one = decode_all(&fx(ALPHA[0])).1;
    assert_eq!(r.samples()[44_100], one[0]);
}

// ----- errors (Review Focus 3) ----------------------------------------------------------------

#[test]
fn a_bad_or_vanished_file_reports_its_own_key_and_advances() {
    let mut r = rig(false);
    r.queue(&[fx("Loose/broken.mp3"), fx("Loose/vanished.mp3"), fx(ALPHA[0])], 0, true);
    r.consume(1);
    assert_eq!(r.errors(), vec![0, 1]);
    assert_eq!(r.starts(), vec![(2, 0)]);
    assert_eq!(r.last_status().key, Some(r.keys[2]));
}

#[test]
fn a_wav_of_zero_hz_is_reported_and_the_decoder_goes_on() {
    let dir = tempfile::tempdir().unwrap();
    let zero = dir.path().join("zero.wav");
    write_wav(&zero, 0, 1, 1_000, |_, _| 0.2);
    let mut r = rig(false);
    r.queue(&[zero.clone(), fx(ALPHA[0]), zero], 0, true);
    r.consume(1);
    assert_eq!(r.errors(), vec![0]);
    assert_eq!(r.starts(), vec![(1, 0)]);
    // And once more, for a decoder that only got over the first.
    r.consume(44_099);
    r.wait_stopped();
    assert_eq!(r.errors(), vec![0, 2]);
    r.play_alpha();
    r.consume(1);
    assert_eq!(r.starts().len(), 2);
}

#[test]
fn an_all_bad_tail_stops_without_a_spurious_start() {
    let mut r = rig(false);
    r.queue(&[fx(ALPHA[0]), fx("Loose/broken.mp3"), fx("Loose/vanished.mp3")], 0, true);
    r.consume(44_100);
    let s = r.wait_stopped();
    assert_eq!(r.starts(), vec![(0, 0)]);
    assert_eq!(r.errors(), vec![1, 2]);
    assert_eq!((s.key, s.position_ms), (Some(r.keys[0]), 0));
}

#[test]
fn an_all_bad_queue_terminates() {
    let mut r = rig(false);
    r.queue(&[fx("Loose/broken.mp3"), fx("Loose/vanished.mp3")], 0, true);
    let s = r.wait_stopped();
    assert!(!s.playing);
    assert_eq!(r.errors(), vec![0, 1]);
    assert!(r.starts().is_empty());
}

// ----- gain -----------------------------------------------------------------------------------

#[test]
fn volume_follows_the_cube_law_through_a_ramp() {
    let mut r = rig(false);
    r.send(AudioCmd::SetVolume(0.5));
    r.play_alpha();
    r.consume(2_000);
    let refs = reference();
    let got = r.samples();
    for i in 0..2_000 {
        assert_eq!(got[i], refs[i] * 0.125, "frame {i}");
    }
    r.send(AudioCmd::SetVolume(1.0));
    r.consume(1_000);
    let got = r.samples();
    // 15 ms at 44.1 kHz is 661.5 frames; afterwards the gain is exactly one.
    for i in 2_000..2_662 {
        assert!(got[i].abs() <= refs[i].abs() + 1e-7, "frame {i} overshoots");
    }
    for i in 2_663..3_000 {
        assert_eq!(got[i], refs[i], "frame {i}");
    }
}

#[test]
fn pause_fades_out_in_five_ms_and_play_fades_back_in() {
    let mut r = rig(false);
    r.play_alpha();
    r.consume(1_000);
    r.send(AudioCmd::Pause);
    let n = r.ctl.consume_until_silent(10_000, WAIT).unwrap();
    assert!((219..=222).contains(&n), "fade took {n} frames");
    r.sync();
    let s = r.last_status();
    assert_eq!((s.playing, s.position_ms), (false, (1_000 + n) * 1_000 / 44_100));
    let refs = reference();
    let got = r.samples();
    let last = 1_000 + n as usize - 1;
    assert!(got[last].abs() <= refs[last].abs() * 0.01 + 1e-7);
    r.send(AudioCmd::Play);
    r.consume(400);
    let got = r.samples();
    let first = 1_000 + n as usize;
    assert_eq!(got[first], 0.0, "resume starts from silence");
    assert_eq!(got[first + 300], refs[first + 300]);
}

#[test]
fn mute_ramps_to_silence() {
    let mut r = rig(false);
    r.play_alpha();
    r.consume(100);
    r.send(AudioCmd::SetMuted(true));
    r.consume(1_000);
    let got = r.samples();
    assert!(got[800..1_100].iter().all(|v| *v == 0.0));
    assert!(r.last_status().muted);
}

// ----- seeking --------------------------------------------------------------------------------

#[test]
fn a_final_seek_is_confirmed_where_it_landed() {
    let dir = tempfile::tempdir().unwrap();
    let a = long_wav(dir.path(), "a.wav", 300.0, 5);
    let mut r = rig(false);
    r.queue(&[a.clone(), a.clone()], 0, true);
    r.consume(100);
    let k0 = r.keys[0];
    let k1 = r.keys[1];
    // A seek aimed at another occurrence is stale and ignored; a drag does not confirm.
    r.send(AudioCmd::SeekTo { key: k1, ms: 1_000, final_seek: true });
    r.send(AudioCmd::SeekTo { key: k0, ms: 1_500, final_seek: false });
    assert!(!r.events.iter().any(|e| matches!(e, AudioEvent::Seeked { .. })));
    r.send(AudioCmd::SeekTo { key: k0, ms: 2_000, final_seek: true });
    let landed = match r.wait_for(|e| matches!(e, AudioEvent::Seeked { .. })) {
        AudioEvent::Seeked { key, position_ms } => {
            assert_eq!(key, k0);
            position_ms
        }
        _ => unreachable!(),
    };
    assert_eq!(landed, 2_000);
    let before = r.samples().len();
    r.consume(400);
    let s = r.last_status();
    assert_eq!(s.key, Some(k0));
    assert!(s.position_ms >= 2_000);
    let mut d = open(&a).unwrap();
    d.seek(2_000).unwrap();
    let mut want = Vec::new();
    while want.len() < 400 {
        d.read(&mut want).unwrap();
    }
    let got = r.samples();
    // After the 5 ms (40-frame) fade-in the audio is exactly the decoder's from the seek point.
    assert_eq!(got[before + 40..before + 400], want[40..400]);
    assert!(r.starts().iter().all(|(o, _)| *o == 0));
}

/// A drag over a song that is shorter than its file says must not start the next one.
#[test]
fn a_drag_past_the_real_end_stays_in_the_song() {
    let dir = tempfile::tempdir().unwrap();
    let Some(path) = ffmpeg_or_skip(overstated_mp3(dir.path(), "vbr.mp3")) else { return };
    let (spec, samples) = decode_all(&path);
    let real = samples.len() as u64 * 1_000 / spec.rate as u64;
    let stated = open(&path).unwrap().duration_ms().unwrap();
    assert!(stated > real + 2_000, "{stated} ms stated, {real} ms there");
    let mut r = rig(false);
    r.queue(&[path, fx(ALPHA[0])], 0, true);
    r.consume(1_000);
    let k0 = r.keys[0];
    // Far past the end, just past it, and so close to it that it would be over at once.
    for ms in [stated - 1_000, real + 10, real - 200] {
        r.send(AudioCmd::SeekTo { key: k0, ms, final_seek: false });
        r.consume(22_050);
        let s = r.last_status();
        assert_eq!((s.key, s.playing), (Some(k0), true), "{ms} of {real}");
        assert!((real - 1_050..=real - 440).contains(&s.position_ms), "{ms}: at {} of {real}", s.position_ms);
    }
    // A place that leaves enough is the one that was asked for.
    r.send(AudioCmd::SeekTo { key: k0, ms: real - 2_000, final_seek: false });
    r.consume(441);
    let at = r.last_status().position_ms;
    assert!((real - 2_030..=real - 1_950).contains(&at), "{at} of {real}");
    // Paused there, it goes on from the same place however little is left.
    r.consume(44_100 * 18 / 10);
    r.send(AudioCmd::Pause);
    let before = r.last_status().position_ms;
    r.send(AudioCmd::SeekTo { key: k0, ms: before, final_seek: true });
    let at = r.last_status().position_ms;
    assert!(at.abs_diff(before) <= 30, "{before} became {at}");
    // Letting go past the end is the end.
    r.send(AudioCmd::Play);
    r.send(AudioCmd::SeekTo { key: k0, ms: stated - 1_000, final_seek: true });
    r.consume(1_000);
    assert_eq!(r.last_status().key, Some(r.keys[1]));
}

/// What one packet of the WAVs here holds: 1,152 frames at 8 kHz. A measured end is the end of
/// a packet, also of one that was cut off.
const PACKET_MS: u32 = 144;

/// Plays on from a preview near the end: the engine says where that is, and the next song
/// starts exactly there.
#[test]
fn a_preview_says_where_the_song_really_ends() {
    let dir = tempfile::tempdir().unwrap();
    let wav = overstated_wav(dir.path(), "cut.wav", 40 * PACKET_MS, 9_000);
    let mp3 = ffmpeg_or_skip(overstated_mp3(dir.path(), "vbr.mp3"));
    for path in [Some(wav), mp3].into_iter().flatten() {
        let (spec, samples) = decode_all(&path);
        let (rate, real) = (spec.rate as u64, samples.len() as u64 * 1_000 / spec.rate as u64);
        let stated = open(&path).unwrap().duration_ms().unwrap();
        // Far past the end, a little past it, and so close to it that it is held back; and from
        // more than a second before it.
        for (ms, from) in [(stated, real - 1_000), (real + 400, real - 1_000), (real - 500, real - 1_000), (real - 1_800, real - 1_800)] {
            let of = format!("{}: {ms} of {real}", path.display());
            let mut r = rig_with(false, Timing { status_every: Duration::ZERO, ..Timing::default() });
            r.queue(&[path.clone(), fx(ALPHA[0])], 0, true);
            r.consume(1_000);
            assert_eq!(r.last_status().end_ms, None, "{of}: nobody looked");
            let (k0, k1) = (r.keys[0], r.keys[1]);
            r.send(AudioCmd::SeekTo { key: k0, ms, final_seek: false });
            let s = r.last_status();
            assert!(s.position_ms.abs_diff(from) <= 30, "{of}: at {}", s.position_ms);
            assert_eq!(s.end_ms.is_some(), from == real - 1_000, "{of}: known at once if it was held back");
            // Well before it gets there it knows.
            let mut at = s.position_ms;
            while r.last_status().end_ms.is_none() {
                r.consume(rate / 20);
                at = r.last_status().position_ms;
                assert!(at + 700 < real, "{of}: still unknown at {at}");
            }
            let end = r.last_status().end_ms.unwrap();
            assert!(end.abs_diff(real) <= 1, "{of}: {end}");
            // It stays so while the song plays on, for more than a second in all.
            let frames = samples.len() as u64 - at * rate / 1_000;
            r.consume(frames - rate / 10);
            let s = r.last_status();
            assert_eq!((s.key, s.end_ms, s.playing), (Some(k0), Some(end), true), "{of}");
            r.consume(rate / 10 + 50);
            let s = r.last_status();
            assert_eq!((s.key, s.end_ms), (Some(k1), None), "{of}: the next song has an end of its own");
        }
    }
}

/// A rail that is held past the end comes back for it up to every 80 ms. While the file's size
/// and modification time do not change, it is read to its end once: patching only the WAV header
/// in place with the same length and mtime is not seen until another song opens it.
#[test]
fn the_end_of_a_song_is_measured_once() {
    let dir = tempfile::tempdir().unwrap();
    // Write a 100-packet file whose data chunk header claims 40 packets (leaving trailing bytes).
    let path = overstated_wav(dir.path(), "cut.wav", 100 * PACKET_MS, 100 * PACKET_MS);
    let mut full = std::fs::read(&path).unwrap();
    let short_data = 16 * 40 * PACKET_MS;
    let long_data = 16 * 100 * PACKET_MS;
    full[4..8].copy_from_slice(&(36 + short_data).to_le_bytes());
    full[40..44].copy_from_slice(&short_data.to_le_bytes());
    std::fs::write(&path, &full).unwrap();
    let mtime = std::fs::metadata(&path).unwrap().modified().unwrap();

    let mut r = rig(false);
    r.queue(&[path.clone(), fx(ALPHA[0])], 0, true);
    let k0 = r.keys[0];
    r.send(AudioCmd::SeekTo { key: k0, ms: 50_000, final_seek: false });
    assert_eq!((r.last_status().position_ms, r.last_status().end_ms), (4_760, Some(5_760)));

    // Restore the 100-packet header without changing file length or mtime. In place: the player may
    // still be reading ahead, and an emptied file would end the song for it.
    full[4..8].copy_from_slice(&(36 + long_data).to_le_bytes());
    full[40..44].copy_from_slice(&long_data.to_le_bytes());
    let mut file = std::fs::File::options().write(true).open(&path).unwrap();
    std::io::Write::write_all(&mut file, &full[..44]).unwrap();
    file.set_modified(mtime).unwrap();
    for _ in 0..3 {
        r.consume(800);
        r.send(AudioCmd::SeekTo { key: k0, ms: 50_000, final_seek: false });
        assert_eq!((r.last_status().position_ms, r.last_status().end_ms), (4_760, Some(5_760)));
    }
    // Another song is measured for itself.
    r.queue(&[path], 0, true);
    let k = *r.keys.last().unwrap();
    r.send(AudioCmd::SeekTo { key: k, ms: 50_000, final_seek: false });
    assert_eq!((r.last_status().key, r.last_status().end_ms), (Some(k), Some(14_400)));
}

#[test]
fn a_shorter_replacement_is_remeasured_instead_of_starting_the_next_song() {
    let dir = tempfile::tempdir().unwrap();
    let path = overstated_wav(dir.path(), "cut.wav", 100 * PACKET_MS, 60_000);
    let mut r = rig_with(false, Timing { status_every: Duration::ZERO, ..Timing::default() });
    r.queue(&[path.clone(), fx(ALPHA[0])], 0, true);
    let k0 = r.keys[0];
    r.send(AudioCmd::SeekTo { key: k0, ms: 50_000, final_seek: false });
    assert_eq!((r.last_status().position_ms, r.last_status().end_ms), (13_400, Some(14_400)));

    // Replace the file with a shorter one: a held rail must remeasure and stay in k0.
    overstated_wav(dir.path(), "cut.wav", 40 * PACKET_MS, 60_000);
    r.send(AudioCmd::SeekTo { key: k0, ms: 50_000, final_seek: false });
    assert_eq!((r.last_status().key, r.last_status().position_ms, r.last_status().end_ms), (Some(k0), 4_760, Some(5_760)));
    r.consume(4_000); // 500 ms at 8 kHz
    let s = r.last_status();
    assert_eq!((s.key, s.playing, s.end_ms), (Some(k0), true, Some(5_760)));
    assert!((5_200..=5_350).contains(&s.position_ms), "unexpected position {}", s.position_ms);
}

#[test]
fn a_longer_replacement_is_remeasured_on_preview() {
    let dir = tempfile::tempdir().unwrap();
    let path = overstated_wav(dir.path(), "cut.wav", 40 * PACKET_MS, 60_000);
    let mut r = rig(false);
    r.queue(&[path.clone(), fx(ALPHA[0])], 0, true);
    let k0 = r.keys[0];
    r.send(AudioCmd::SeekTo { key: k0, ms: 50_000, final_seek: false });
    assert_eq!((r.last_status().position_ms, r.last_status().end_ms), (4_760, Some(5_760)));

    // Replace the file with a longer one: a held rail must see the new size/mtime and remeasure.
    overstated_wav(dir.path(), "cut.wav", 100 * PACKET_MS, 60_000);
    r.send(AudioCmd::SeekTo { key: k0, ms: 50_000, final_seek: false });
    let s = r.last_status();
    assert_eq!((s.key, s.position_ms, s.end_ms), (Some(k0), 13_400, Some(14_400)));
}

#[test]
fn a_longer_replacement_clears_the_old_end_when_previewed_before_its_new_end() {
    let dir = tempfile::tempdir().unwrap();
    let path = overstated_wav(dir.path(), "cut.wav", 40 * PACKET_MS, 60_000);
    let mut r = rig(false);
    r.queue(&[path.clone(), fx(ALPHA[0])], 0, true);
    let k0 = r.keys[0];
    r.send(AudioCmd::SeekTo { key: k0, ms: 50_000, final_seek: false });
    assert_eq!((r.last_status().position_ms, r.last_status().end_ms), (4_760, Some(5_760)));

    // Replace with a longer file and preview well before its new 14,400 ms end.
    overstated_wav(dir.path(), "cut.wav", 100 * PACKET_MS, 60_000);
    r.send(AudioCmd::SeekTo { key: k0, ms: 8_000, final_seek: false });
    let s = r.last_status();
    assert_eq!(
        (s.key, s.position_ms, s.end_ms),
        (Some(k0), 8_000, Some(60_000)),
        "stale 5,760 ms end must be replaced by the new file's duration"
    );

    // The reported duration was not stored as a measured end: seeking past the real end still measures 14,400 ms.
    r.send(AudioCmd::SeekTo { key: k0, ms: 50_000, final_seek: false });
    let s = r.last_status();
    assert_eq!((s.key, s.position_ms, s.end_ms), (Some(k0), 13_400, Some(14_400)));
}

// ----- gapless promise scope ------------------------------------------------------------------

#[test]
fn untrimmed_mp3_joins_get_a_short_declick() {
    let dir = tempfile::tempdir().unwrap();
    let Some(a) = ffmpeg_or_skip(untrimmed_mp3(dir.path(), "a.mp3", 1_000)) else { return };
    let Some(b) = ffmpeg_or_skip(untrimmed_mp3(dir.path(), "b.mp3", 1_500)) else { return };
    assert!(!open(&a).unwrap().gapless(), "no LAME header means no reliable trim");
    let la = decode_all(&a).1.len() as u64;
    let lb = decode_all(&b).1.len() as u64;
    let mut r = rig(false);
    r.queue(&[a.clone(), b.clone()], 0, true);
    r.consume(la + lb);
    let got = r.samples();
    let refs = reference_of(&[a, b]);
    let la = la as usize;
    assert_eq!(got[la - 1], 0.0, "the untrimmed tail fades to silence");
    assert_eq!(got[la], 0.0, "the untrimmed head fades in from silence");
    // 5 ms at 44.1 kHz is 220.5 frames; beyond that the audio is untouched.
    assert_eq!(got[la - 400..la - 222], refs[la - 400..la - 222]);
    assert_eq!(got[la + 222..la + 400], refs[la + 222..la + 400]);
    assert_eq!(got[221..la - 222], refs[221..la - 222]);
}

// ----- events and subscribers -----------------------------------------------------------------

#[test]
fn two_subscribers_hear_everything() {
    let mut r = rig(false);
    let other = r.h.subscribe();
    r.play_alpha();
    r.consume(44_101);
    let started = |rx: &[AudioEvent]| rx.iter().filter(|e| matches!(e, AudioEvent::TrackStarted { .. })).count();
    assert_eq!(started(&r.events), 2);
    let mut seen = Vec::new();
    while let Ok(e) = other.try_recv() {
        seen.push(e);
    }
    assert_eq!(started(&seen), 2);
    assert!(seen.iter().any(|e| matches!(e, AudioEvent::Queue { .. })));
}

#[test]
fn the_queue_event_shares_the_published_slice() {
    let mut r = rig(false);
    r.play_alpha();
    let (items, cursor) = r
        .events
        .iter()
        .find_map(|e| match e {
            AudioEvent::Queue { items, cursor } => Some((items.clone(), *cursor)),
            _ => None,
        })
        .unwrap();
    let items: Arc<[phlow_audio::QueueItem]> = items;
    assert_eq!(items.len(), 3);
    assert_eq!(cursor, Some(0));
    assert_eq!(items[1].track, TrackId(2));
}

#[test]
fn status_repeats_while_playing() {
    let mut r = rig(false);
    r.play_alpha();
    r.consume(10);
    // No further commands: every status from here on is a periodic one.
    let deadline = Instant::now() + WAIT;
    let mut periodic = 0;
    while periodic < 2 {
        let e = r.rx.recv_timeout(deadline.saturating_duration_since(Instant::now())).expect("no periodic status");
        if let AudioEvent::Status(s) = e {
            assert!(s.playing);
            periodic += 1;
        }
    }
}

// ----- the null sink ----------------------- -------------------------------------------------

#[test]
fn null_sink_plays_through_the_queue_gaplessly() {
    let (h, rx) = spawn(Box::new(NullSink::new()), true);
    let items: Vec<_> = alpha().iter().map(|p| h.keys().item(TrackId(1), Arc::from(p.as_path()))).collect();
    h.send(AudioCmd::Replace { items, start: 0, play: true });
    let seen = wait_event(&rx, WAIT, |e| matches!(e, AudioEvent::Status(s) if !s.playing));
    let started = seen.iter().filter(|e| matches!(e, AudioEvent::TrackStarted { .. })).count();
    assert_eq!(started, 3);
    assert!(matches!(seen.last(), Some(AudioEvent::Status(s)) if !s.playing && s.position_ms == 0));
}

#[test]
fn null_sink_bad_file_reports_error_and_advances() {
    let (h, rx) = spawn(Box::new(NullSink::new()), true);
    let items = vec![
        h.keys().item(TrackId(1), Arc::from(fx("Loose/broken.mp3").as_path())),
        h.keys().item(TrackId(2), Arc::from(fx(ALPHA[0]).as_path())),
    ];
    let bad = items[0].key;
    let good = items[1].key;
    h.send(AudioCmd::Replace { items, start: 0, play: true });
    let seen = wait_event(&rx, WAIT, |e| matches!(e, AudioEvent::TrackStarted { .. }));
    assert!(seen.iter().any(|e| matches!(e, AudioEvent::Error { key, .. } if *key == bad)));
    assert!(matches!(seen.last(), Some(AudioEvent::TrackStarted { key, .. }) if *key == good));
}

// ----- items that open but yield no audio (fix round 1) ---------------------------------------

#[test]
fn a_silent_item_mid_queue_never_starts() {
    let dir = tempfile::tempdir().unwrap();
    let empty = header_only_wav(dir.path(), "empty.wav");
    let mut r = rig(false);
    r.queue(&[fx(ALPHA[0]), empty, fx(ALPHA[1])], 0, true);
    r.consume(44_100);
    r.consume(1);
    assert_eq!(r.starts(), vec![(0, 0), (2, 44_100)]);
    assert_eq!(r.errors(), vec![1]);
    let refs = reference();
    assert_eq!(r.samples(), refs[..44_101]);
}

#[test]
fn a_silent_item_first_reports_and_the_next_starts_at_zero() {
    let dir = tempfile::tempdir().unwrap();
    let empty = header_only_wav(dir.path(), "empty.wav");
    let mut r = rig(false);
    r.queue(&[empty, fx(ALPHA[0])], 0, true);
    r.consume(1);
    assert_eq!(r.starts(), vec![(1, 0)]);
    assert_eq!(r.errors(), vec![0]);
}

#[test]
fn a_silent_tail_stops_and_rewinds() {
    let dir = tempfile::tempdir().unwrap();
    let empty = header_only_wav(dir.path(), "empty.wav");
    let mut r = rig(false);
    r.queue(&[fx(ALPHA[0]), empty], 0, true);
    r.consume(44_100);
    let s = r.wait_stopped();
    assert_eq!((s.key, s.position_ms, s.playing), (Some(r.keys[0]), 0, false));
    assert_eq!(r.starts(), vec![(0, 0)]);
    assert_eq!(r.errors(), vec![1]);
}

#[test]
fn a_cut_does_not_report_a_bad_item_twice() {
    let dir = tempfile::tempdir().unwrap();
    let short = short_wav(dir.path(), "short.wav", 2_205);
    let empty = header_only_wav(dir.path(), "empty.wav");
    let mut r = rig(false);
    r.queue(&[fx(ALPHA[0]), short, empty, fx(ALPHA[2])], 0, true);
    r.consume(44_000);
    // The short item, the bad one and the start of the last are all decoded ahead.
    assert!(r.ctl.wait_buffered(44_100 + 2_205 + 100, WAIT));
    r.sync();
    r.remove_and_wait(1);
    r.consume(101);
    assert_eq!(r.starts(), vec![(0, 0), (3, 44_100)]);
    assert_eq!(r.errors(), vec![2]);
}

#[test]
fn seeking_to_zero_does_not_restart_the_song() {
    let mut r = rig(false);
    r.play_alpha();
    r.consume(100);
    r.send(AudioCmd::Seek(0));
    r.consume(10);
    assert_eq!(r.starts(), vec![(0, 0)]);
}

#[test]
fn startup_silence_is_not_an_underrun() {
    // The output alone: with an engine the decoder may be there before the first callback, or halfway.
    let spec = StreamSpec { rate: 8_000, channels: 1 };
    let clock = Arc::new(StreamClock::new(1, spec));
    let metrics = Arc::new(SinkMetrics::default());
    let (mut tx, rx) = rtrb::RingBuffer::new(1_000);
    let mut out = Renderer::new(rx, clock, metrics.clone());
    let mut block = [1.0; 256];
    assert_eq!(out.render(&mut block, Instant::now()), 0);
    assert_eq!((block, metrics.underruns()), ([0.0; 256], 0), "nothing was written yet");
    for _ in 0..300 {
        tx.push(0.5).unwrap();
    }
    assert_eq!(out.render(&mut block, Instant::now()), 256);
    assert_eq!(metrics.underruns(), 0);
    assert_eq!(out.render(&mut block, Instant::now()), 44);
    assert_eq!(metrics.underruns(), 1, "once it plays, silence is a loss");
}

#[test]
fn a_paused_engine_sends_no_periodic_status() {
    let mut r = rig_with(false, Timing { status_every: Duration::from_millis(1), ..Timing::default() });
    r.play_alpha();
    r.consume(1_000);
    r.send(AudioCmd::Pause);
    r.ctl.consume_until_silent(10_000, WAIT).unwrap();
    r.sync();
    let before = r.events.len();
    // Several coordinator wakes (paused wakes every 50 ms) at a 1 ms status interval.
    for _ in 0..3 {
        assert!(r.rx.recv_timeout(Duration::from_millis(60)).is_err(), "a paused engine sent an event");
        r.sync();
    }
    assert_eq!(r.events.len(), before);
}

#[test]
fn a_long_pause_releases_the_stream_and_play_resumes_in_place() {
    let mut r = rig_with(false, Timing { pause_hold: Duration::from_millis(20), ..Timing::default() });
    r.play_alpha();
    r.consume(10_000);
    r.send(AudioCmd::Pause);
    let n = r.ctl.consume_until_silent(10_000, WAIT).unwrap();
    assert!(r.ctl.wait_stopped(WAIT), "the paused stream was never released");
    r.sync();
    let s = r.last_status();
    assert!(!s.playing);
    let pos = (10_000 + n) * 1_000 / 44_100;
    assert!(s.position_ms.abs_diff(pos) <= 1, "position {} after release, expected {pos}", s.position_ms);
    r.send(AudioCmd::Play);
    r.consume(1_000);
    assert_eq!(r.ctl.specs().len(), 2, "resume reopened a stream");
    assert_eq!(r.starts(), vec![(0, 0)], "resuming is not a new start");
    assert_eq!(r.last_status().key, Some(r.keys[0]));
}

#[test]
fn a_silent_tail_at_another_rate_still_rewinds_the_last_song() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("empty48.wav");
    write_wav(&p, 48_000, 1, 48_000, |_, _| 0.0);
    let bytes = std::fs::read(&p).unwrap();
    std::fs::write(&p, &bytes[..44]).unwrap();
    let mut r = rig(false);
    r.queue(&[fx(ALPHA[0]), p], 0, true);
    r.consume(44_100);
    let s = r.wait_stopped();
    assert_eq!((s.key, s.position_ms, s.playing), (Some(r.keys[0]), 0, false));
    assert_eq!(r.starts(), vec![(0, 0)]);
    assert_eq!(r.errors(), vec![1]);
}

// ----- rewind scope and cuts at the play head (follow-up) -------------------------------------

#[test]
fn skipping_onto_a_silent_last_item_does_not_rewind_to_the_song_left_behind() {
    let dir = tempfile::tempdir().unwrap();
    let empty = header_only_wav(dir.path(), "empty.wav");
    let mut r = rig(false);
    r.queue(&[fx(ALPHA[0]), empty], 0, true);
    r.consume(100);
    r.send(AudioCmd::Next);
    let s = r.wait_stopped();
    assert_eq!((s.key, s.playing), (Some(r.keys[1]), false));
    let cursor = r.events.iter().rev().find_map(|e| match e {
        AudioEvent::Queue { cursor, .. } => Some(*cursor),
        _ => None,
    });
    assert_eq!(cursor, Some(Some(1)));
    assert_eq!(r.starts(), vec![(0, 0)]);
    assert_eq!(r.errors(), vec![1]);
}

#[test]
fn jumping_to_a_silent_last_item_does_not_rewind_to_the_song_left_behind() {
    let dir = tempfile::tempdir().unwrap();
    let empty = header_only_wav(dir.path(), "empty.wav");
    let mut r = rig(false);
    r.queue(&[fx(ALPHA[0]), fx(ALPHA[1]), empty], 0, true);
    r.consume(100);
    r.send(AudioCmd::Jump(r.keys[2]));
    let s = r.wait_stopped();
    assert_eq!((s.key, s.playing), (Some(r.keys[2]), false));
    assert_eq!(r.errors(), vec![2]);
}

#[test]
fn a_cut_at_the_play_head_does_not_report_a_bad_item_twice() {
    let dir = tempfile::tempdir().unwrap();
    let empty = header_only_wav(dir.path(), "empty.wav");
    let mut r = rig(false);
    r.queue(&[fx(ALPHA[0]), empty, fx(ALPHA[1]), fx(ALPHA[2])], 0, true);
    // Stop exactly on the boundary: the silent item's error is due and reported here.
    r.consume(44_100);
    assert!(r.ctl.wait_buffered(44_200, WAIT));
    r.sync();
    assert_eq!(r.errors(), vec![1]);
    // The cut starts exactly at the play head.
    r.remove_and_wait(2);
    r.consume(1);
    assert_eq!(r.starts(), vec![(0, 0), (3, 44_100)]);
    assert_eq!(r.errors(), vec![1], "reported once");
}

// ----- output failures ------------------------------------------------------------------------

#[test]
fn a_failed_output_pauses_at_the_position_and_reports_an_error() {
    let mut r = rig(true);
    r.play_alpha();
    r.consume(22_050);
    assert!(r.ctl.fail("output went away"), "no stream to fail");
    let e = r.wait_for(|e| matches!(e, AudioEvent::Error { .. }));
    let AudioEvent::Error { key, message } = e else { unreachable!() };
    assert_eq!((key, message.as_str()), (r.keys[0], "output went away"));
    let s = r.wait_stopped();
    assert_eq!((s.key, s.playing, s.position_ms), (Some(r.keys[0]), false, 500));
    assert!(r.ctl.wait_stopped(WAIT), "the failed stream was not stopped");
    // Play reopens a stream at the same place.
    r.send(AudioCmd::Play);
    r.consume(441);
    assert_eq!(r.ctl.specs().len(), 2, "play must open a fresh stream");
    let s = r.last_status();
    assert!(s.playing);
    assert_eq!(r.errors(), vec![0]);
}

#[test]
fn a_failure_reported_for_another_epoch_is_ignored() {
    let mut r = rig(true);
    r.play_alpha();
    r.consume(4_410);
    r.ctl.metrics().report_failure(u64::MAX, "stale");
    r.consume(4_410);
    assert!(r.errors().is_empty());
    assert!(r.last_status().playing);
}

// ----- edits of what is to come ---------------------------------------------------------------

#[test]
fn a_song_put_next_is_heard_next_though_another_was_buffered() {
    let mut r = rig(false);
    r.queue(&[fx(ALPHA[0]), fx(ALPHA[1])], 0, true);
    r.consume(44_000);
    r.wait_staged(1);
    let more = r.items(&[fx(ALPHA[2])]);
    r.send(AudioCmd::Insert { items: more, after: None });
    assert_eq!(r.last_status().key, Some(r.keys[0]));
    r.consume(101);
    assert_eq!(r.starts(), vec![(0, 0), (2, 44_100)]);
    // Up to the join nothing is lost or repeated.
    assert_eq!(r.samples()[..44_100], reference()[..44_100]);
}

#[test]
fn moving_an_entry_and_putting_it_back_leaves_no_trace_in_the_sound() {
    let mut r = rig(false);
    r.queue(&alpha(), 0, true);
    r.consume(44_000);
    r.wait_staged(1);
    let before = r
        .events
        .iter()
        .rev()
        .find_map(|e| match e {
            AudioEvent::Queue { items, .. } => Some(items[1..].to_vec()),
            _ => None,
        })
        .unwrap();
    r.send(AudioCmd::Move { key: r.keys[2], after: None });
    r.send(AudioCmd::SetUpcoming(vec![]));
    r.send(AudioCmd::SetUpcoming(before));
    assert!(r.last_status().playing);
    r.consume(44_200);
    assert_eq!(r.starts()[..2], [(0, 0), (1, 44_100)]);
    assert_eq!(r.samples(), reference()[..88_200]);
}

#[test]
fn a_queue_that_was_replaced_comes_back_at_its_second() {
    let mut r = rig(false);
    let old = r.items(&alpha());
    r.send(AudioCmd::Replace { items: old.clone(), start: 1, play: true });
    r.consume(4_410);
    r.queue(&[fx(ALPHA[0])], 0, true);
    r.consume(1_000);
    r.send(AudioCmd::Replace { items: old.clone(), start: 1, play: true });
    r.send(AudioCmd::SeekTo { key: old[1].key, ms: 500, final_seek: true });
    r.consume(1);
    let s = r.last_status();
    assert_eq!((s.key, s.playing), (Some(old[1].key), true));
    assert!((500..520).contains(&s.position_ms), "{}", s.position_ms);
}

#[test]
fn the_delay_is_told_and_moves_nothing() {
    let mut r = rig(false);
    r.play_alpha();
    r.consume(4_410);
    r.send(AudioCmd::SetVolume(0.9));
    let before = r.last_status();
    assert_eq!((before.position_ms, before.delay), (100, Duration::ZERO));
    r.ctl.set_delay(ms(200));
    r.send(AudioCmd::SetVolume(0.8));
    let after = r.last_status();
    assert_eq!((after.position_ms, after.at, after.delay), (before.position_ms, before.at, ms(200)));

    // Another stream does not know it before its first callback.
    r.send(AudioCmd::Pause);
    r.ctl.consume_until_silent(4_410, WAIT).unwrap();
    r.events.clear();
    r.send(AudioCmd::Jump(r.keys[2]));
    r.consume(1);
    assert_eq!(r.ctl.specs().len(), 2);
    assert_eq!(r.starts(), vec![(2, 0)]);
    assert!(r.statuses().iter().all(|s| s.delay == ms(200)), "{:?}", r.statuses());
}
