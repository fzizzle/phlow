//! Whether the Mac runs on its battery.

use std::ffi::{CStr, c_char, c_int};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

/// `kIOPSNotifyPowerSource`: posted when the Mac goes from one source of power to another.
const SOURCE: &CStr = c"com.apple.system.powersources.source";

/// `kIOPSTimeRemainingUnlimited`: on external power.
const UNLIMITED: f64 = -2.0;

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOPSGetTimeRemainingEstimate() -> f64;
}

unsafe extern "C" {
    fn notify_register_check(name: *const c_char, token: *mut c_int) -> u32;
    fn notify_check(token: c_int, check: *mut c_int) -> u32;
}

/// Cheap enough to ask for each frame: as long as nothing was plugged in or pulled out it reads
/// one number in shared memory (notify(3)). A supply that is itself a battery counts as one.
pub fn on_battery() -> bool {
    static TOKEN: OnceLock<Option<c_int>> = OnceLock::new();
    static LAST: AtomicBool = AtomicBool::new(false);
    let token = *TOKEN.get_or_init(|| {
        let mut token = 0;
        // SAFETY: the name ends in a zero and `token` is there to be written.
        (unsafe { notify_register_check(SOURCE.as_ptr(), &mut token) } == 0).then_some(token)
    });
    // The first look after registering always says that something changed.
    let changed = token.is_none_or(|token| {
        let mut check = 0;
        // SAFETY: the token was registered above and is never given back.
        unsafe { notify_check(token, &mut check) != 0 || check != 0 }
    });
    if changed {
        // SAFETY: it takes nothing and gives back a number.
        LAST.store(limited(unsafe { IOPSGetTimeRemainingEstimate() }), Ordering::Relaxed);
    }
    LAST.load(Ordering::Relaxed)
}

/// Minutes that are not known yet are those of a battery too.
fn limited(estimate: f64) -> bool {
    estimate != UNLIMITED
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn only_external_power_is_without_a_limit() {
        assert!(!limited(UNLIMITED));
        assert!(limited(-1.0), "unplugged a moment ago");
        assert!(limited(3_600.0));
    }

    #[test]
    fn it_agrees_with_pmset() {
        let said = std::process::Command::new("pmset").args(["-g", "batt"]).output().unwrap();
        let said = String::from_utf8(said.stdout).unwrap();
        let outside = said.contains("'AC Power'");
        assert_eq!(on_battery(), !outside, "{said}");
        assert_eq!(on_battery(), !outside, "and again, from what it knows");
    }

    #[test]
    fn asking_again_costs_next_to_nothing() {
        on_battery();
        let start = Instant::now();
        for _ in 0..10_000 {
            on_battery();
        }
        let each = start.elapsed() / 10_000;
        eprintln!("{each:?} each");
        assert!(each.as_micros() < 20, "{each:?} each");
    }
}
