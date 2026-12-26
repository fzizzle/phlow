//! `--pose scene`: what a listening view costs while it plays, while songs change, with the
//! playbar up, paused, and after it was left. `qa/live.sh` reads the graphics card and the processor meanwhile, and
//! `qa/scene.py` puts the two together.
//!
//! Each spell says `scene: begin NAME`, and at its end one line of JSON.

use std::io::Write;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use gpui::{AsyncWindowContext, Context, Task, WeakEntity, Window};
use phlow_live::{Build, Frame, Picture, State};

use crate::root::PhlowRoot;
use crate::root::player::Transport;

pub(in crate::root) const POSE: &str = "scene";
/// A spell, unless it is told how long.
const SPELL: f32 = 10.0;
/// From the launch to the first of them at least.
const PLACED: Duration = Duration::from_secs(3);
/// For the picture to come, and for the playbar to go.
const COME: Duration = Duration::from_secs(20);
const CHANGES: usize = 10;
const CHANGE: Duration = Duration::from_millis(1500);

/// When each picture was drawn, and how long every call of `draw` took.
#[derive(Default)]
struct Drawn {
    at: Vec<Instant>,
    took: Vec<Duration>,
}

#[derive(Clone, Default)]
pub(super) struct Notes(Arc<Mutex<Drawn>>);

impl Notes {
    /// The same picture, which notes here what it does.
    pub(super) fn wrap(&self, build: Arc<Build>) -> Arc<Build> {
        let notes = self.clone();
        Arc::new(move |device, queue| Ok(Box::new(Noted { picture: build(device, queue)?, notes: notes.clone() })))
    }

    fn take(&self) -> Drawn {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

struct Noted {
    picture: Box<dyn Picture>,
    notes: Notes,
}

impl Picture for Noted {
    fn size(&self, place: [u32; 2]) -> [u32; 2] {
        self.picture.size(place)
    }

    fn draw(&mut self, frame: &mut Frame<'_>) -> gpui::Result<bool> {
        let since = Instant::now();
        let drew = self.picture.draw(frame);
        let mut drawn = self.notes.0.lock().unwrap_or_else(PoisonError::into_inner);
        drawn.took.push(since.elapsed());
        if matches!(drew, Ok(true)) {
            drawn.at.push(Instant::now());
        }
        drew
    }
}

/// The run of the pose. It outlives the view that it measures.
#[derive(Default)]
pub(in crate::root) struct SceneRun {
    /// There is one in this pose only.
    pub(super) notes: Option<Notes>,
    task: Option<Task<()>>,
    done: bool,
}

impl PhlowRoot {
    /// Runs the spells once. Returns whether they are over.
    pub(in crate::root) fn scene_run(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let run = &mut self.scene_run;
        if run.task.is_none() {
            run.notes = Some(Notes::default());
            let spell = Duration::from_secs_f32(self._bench.as_ref().and_then(|b| b.seconds).unwrap_or(SPELL));
            let placed = PLACED.saturating_sub(self.started.elapsed());
            // By timers of its own: a frame asked for here would count as one of the view's.
            self.scene_run.task = Some(cx.spawn_in(window, async move |this, cx| {
                let _ = spells(&this, placed, spell, cx).await;
                let _ = this.update(cx, |this, cx| {
                    this.scene_run.done = true;
                    cx.notify();
                });
            }));
        }
        self.scene_run.done
    }

    /// Whether the view is as it stays: its picture there, and the playbar gone.
    fn scene_settled(&self) -> bool {
        self.immersive() && self.immersive.rests() && (!self.scene_on() || self.scene_covers() || self.scene_failed())
    }

    fn scene_failed(&self) -> bool {
        self.scene.on.as_ref().is_some_and(|on| matches!(on.live.state(), State::Failed(_)))
    }
}

async fn spells(
    this: &WeakEntity<PhlowRoot>,
    placed: Duration,
    spell: Duration,
    cx: &mut AsyncWindowContext,
) -> gpui::Result<()> {
    let wait = |time: Duration, cx: &AsyncWindowContext| cx.background_executor().timer(time);
    wait(placed, cx).await;
    toggle_view(this, cx)?;
    let since = Instant::now();
    while !this.read_with(cx, |this, _| this.scene_settled())? && since.elapsed() < COME {
        wait(Duration::from_millis(100), cx).await;
    }
    wait(Duration::from_secs(1), cx).await;

    let begun = begin(this, "playing", cx)?;
    wait(spell, cx).await;
    end(this, "playing", begun, cx)?;

    let begun = begin(this, "changes", cx)?;
    for _ in 0..CHANGES {
        this.update(cx, |this, cx| this.transport(Transport::Next, cx))?;
        wait(CHANGE, cx).await;
    }
    end(this, "changes", begun, cx)?;

    // Somebody is there all the time, so that the playbar stays.
    this.update(cx, |this, cx| this.stir(cx))?;
    wait(Duration::from_secs(1), cx).await;
    let begun = begin(this, "awake", cx)?;
    while begun.elapsed() < spell {
        this.update(cx, |this, cx| this.stir(cx))?;
        wait(Duration::from_secs(1).min(spell.saturating_sub(begun.elapsed())), cx).await;
    }
    end(this, "awake", begun, cx)?;

    this.update(cx, |this, cx| this.transport(Transport::Toggle, cx))?;
    wait(Duration::from_secs(5), cx).await;
    let begun = begin(this, "paused", cx)?;
    wait(spell, cx).await;
    end(this, "paused", begun, cx)?;

    toggle_view(this, cx)?;
    wait(Duration::from_secs(3), cx).await;
    let begun = begin(this, "left", cx)?;
    wait(spell, cx).await;
    end(this, "left", begun, cx)
}

fn toggle_view(this: &WeakEntity<PhlowRoot>, cx: &mut AsyncWindowContext) -> gpui::Result<()> {
    this.update_in(cx, |this, window, cx| {
        let action = this.browse.toggle_listening();
        this.act(action, window, cx);
        cx.notify();
    })
}

fn begin(this: &WeakEntity<PhlowRoot>, name: &str, cx: &mut AsyncWindowContext) -> gpui::Result<Instant> {
    this.read_with(cx, |this, _| _ = this.scene_run.notes.as_ref().map(Notes::take))?;
    say(&format!("scene: begin {name}"));
    Ok(Instant::now())
}

fn end(this: &WeakEntity<PhlowRoot>, name: &str, begun: Instant, cx: &mut AsyncWindowContext) -> gpui::Result<()> {
    let line = this.read_with(cx, |this, _| {
        let drawn = this.scene_run.notes.as_ref().map(Notes::take).unwrap_or_default();
        let state = match this.scene.on.as_ref().map(|on| on.live.state()) {
            None => "none",
            Some(State::Waiting) => "waiting",
            Some(State::Ready) => "ready",
            Some(State::Failed(_)) => "failed",
        };
        let step = this.scene.pace.step();
        // What the view asks for itself, which is no whole part of the screen's rate.
        let every = this.scene.on.as_ref().map(|on| on.feed.get().every.as_secs_f64() * 1e3);
        let every = every.map_or("null".to_owned(), |every| format!("{every:.3}"));
        format!(
            r#"{{"spell":"{name}",{},"every_ms":{every},"quality":{},"times":{},"still":{},"rests":{},"state":"{state}"}}"#,
            numbers(&drawn, begun, Instant::now()),
            step.quality,
            step.times,
            step.still,
            this.immersive.rests(),
        )
    })?;
    say(&line);
    Ok(())
}

fn say(line: &str) {
    println!("{line}");
    let _ = std::io::stdout().flush();
}

/// How many pictures there were, and how far apart. The longest interval may also be one that
/// the spell began or ended with.
fn numbers(drawn: &Drawn, begun: Instant, ended: Instant) -> String {
    let ms = |from: Instant, to: Instant| to.saturating_duration_since(from).as_secs_f64() * 1e3;
    let at: Vec<_> = drawn.at.iter().copied().filter(|at| (begun..=ended).contains(at)).collect();
    let mut apart: Vec<f64> = at.windows(2).map(|two| ms(two[0], two[1])).collect();
    apart.sort_by(f64::total_cmp);
    let share = |q: f64| apart.get(((apart.len() as f64 * q).ceil() as usize).max(1) - 1).copied();
    let edges = at.first().map(|first| ms(begun, *first)).into_iter().chain(at.last().map(|last| ms(*last, ended)));
    let longest = edges.chain(apart.last().copied()).reduce(f64::max);
    let show = |v: Option<f64>| v.map_or("null".to_owned(), |v| format!("{v:.2}"));
    let mut took: Vec<f64> = drawn.took.iter().map(|took| took.as_secs_f64() * 1e3).collect();
    took.sort_by(f64::total_cmp);
    let of_draws = |q: f64| took.get(((took.len() as f64 * q).ceil() as usize).max(1) - 1).copied();
    format!(
        r#""seconds":{:.2},"pictures":{},"median_ms":{},"p99_ms":{},"longest_ms":{},"draw_ms":{:.2},"draw_median_ms":{},"draw_p99_ms":{}"#,
        ms(begun, ended) / 1e3,
        at.len(),
        show(share(0.5)),
        show(share(0.99)),
        show(longest),
        took.last().copied().unwrap_or(0.0),
        show(of_draws(0.5)),
        show(of_draws(0.99)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stop_shows_wherever_it_is() {
        let begun = Instant::now();
        let at = |ms: u64| begun + Duration::from_millis(ms);
        let none = Drawn { at: vec![at(0) - Duration::from_millis(5)], took: Vec::new() };
        let says = numbers(&none, at(0), at(1000));
        assert!(says.contains(r#""pictures":0,"median_ms":null,"p99_ms":null,"longest_ms":null"#), "{says}");

        // One in 100 that is late, and then the last ones that never came.
        let mut times: Vec<_> = (1..=100).map(|n| at(10 * n)).collect();
        times.extend((0..100).map(|n| at(1040 + 10 * n)));
        let drawn = Drawn { at: times, took: vec![Duration::from_millis(3), Duration::from_millis(1), Duration::from_millis(1)] };
        let says = numbers(&drawn, at(0), at(2035));
        assert!(says.contains(r#""pictures":200,"median_ms":10.00,"p99_ms":10.00,"longest_ms":40.00,"draw_ms":3.00,"draw_median_ms":1.00,"draw_p99_ms":3.00"#), "{says}");
        assert!(numbers(&drawn, at(0), at(2500)).contains(r#""longest_ms":470.00"#));
    }
}
