//! Where the parts of a song start: neighbouring seconds that sound most alike are joined
//! until as many groups are left as the song should have parts.

/// What one second sounds like: its 12 pitch classes, six bands and brightness, each 0 to 1.
pub(super) type Second = [f32; 19];

struct Group {
    start: usize,
    seconds: f32,
    mean: Second,
}

/// The starts in seconds, `wanted` of them or only 0 for a song that is not longer than that.
pub(super) fn parts(seconds: Vec<Second>, wanted: usize) -> Vec<f32> {
    if seconds.len() <= wanted {
        return vec![0.0];
    }
    let mut groups: Vec<Group> =
        seconds.into_iter().enumerate().map(|(start, mean)| Group { start, seconds: 1.0, mean }).collect();
    // What it costs to join each group with the one after it.
    let mut costs: Vec<f32> = groups.windows(2).map(|w| cost(&w[0], &w[1])).collect();
    while groups.len() > wanted.max(1) {
        let least = (1..costs.len()).fold(0, |least, i| if costs[i] < costs[least] { i } else { least });
        let gone = groups.remove(least + 1);
        costs.remove(least);
        let kept = &mut groups[least];
        let all = kept.seconds + gone.seconds;
        for (a, b) in kept.mean.iter_mut().zip(gone.mean) {
            *a = (*a * kept.seconds + b * gone.seconds) / all;
        }
        kept.seconds = all;
        if least > 0 {
            costs[least - 1] = cost(&groups[least - 1], &groups[least]);
        }
        if least < costs.len() {
            costs[least] = cost(&groups[least], &groups[least + 1]);
        }
    }
    groups.iter().map(|g| g.start as f32).collect()
}

/// By how much the squared distances from the mean grow.
fn cost(a: &Group, b: &Group) -> f32 {
    let apart: f32 = a.mean.iter().zip(&b.mean).map(|(a, b)| (a - b) * (a - b)).sum();
    a.seconds * b.seconds / (a.seconds + b.seconds) * apart
}
