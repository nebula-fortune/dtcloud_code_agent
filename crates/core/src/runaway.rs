/// Default threshold for `RunawayDetector` — number of consecutive
/// identical chars that count as a runaway. Picked to leave normal
/// content alone (longest legitimate repeat we've observed in code
/// dumps is ~200 underscores in a horizontal rule) while still
/// catching a degenerate model that's repeated a single token for
/// kilobytes (atomgit issue #225).
pub const DEFAULT_RUNAWAY_THRESHOLD: usize = 1024;

/// Stream-side guard that flags a degenerate delta sequence — a
/// reasoning-model gets stuck in an autoregressive loop and starts
/// emitting the same character forever, eating tokens until the
/// caller's quota runs out.
///
/// Feed each visible delta text into `feed`; the detector returns
/// `Some(reason)` as soon as `threshold` consecutive identical chars
/// have arrived across deltas. State persists between calls, so a
/// runaway split across many small deltas still trips at the same
/// point as one giant delta would. Returning `None` means "no
/// runaway yet, keep going".
#[derive(Debug, Clone)]
pub struct RunawayDetector {
    last_char: Option<char>,
    repeat_count: usize,
    threshold: usize,
}

impl RunawayDetector {
    pub fn new(threshold: usize) -> Self {
        Self {
            last_char: None,
            repeat_count: 0,
            threshold: threshold.max(1),
        }
    }

    pub fn with_default_threshold() -> Self {
        Self::new(DEFAULT_RUNAWAY_THRESHOLD)
    }

    /// Feed a delta. Returns `Some(reason)` on the first delta that
    /// pushes the running repeat count over or at the threshold. After
    /// that the detector keeps state and every subsequent feed also
    /// returns `Some(reason)` while the same character keeps arriving
    /// — the runaway keeps growing, so the caller keeps getting warned
    /// rather than silently accumulating. `reset()` is the way to clear
    /// state between distinct streams (e.g. after a tool-call boundary
    /// where the visible text channel restarts).
    pub fn feed(&mut self, text: &str) -> Option<String> {
        for c in text.chars() {
            if self.last_char == Some(c) {
                self.repeat_count = self.repeat_count.saturating_add(1);
            } else {
                self.last_char = Some(c);
                self.repeat_count = 1;
            }
            if self.repeat_count >= self.threshold {
                return Some(format!(
                    "model emitted {:?} {} times in a row — looks like an autoregressive runaway, aborting stream",
                    c, self.repeat_count
                ));
            }
        }
        None
    }

    /// Drop any accumulated state (e.g. after a tool-call boundary
    /// where the visible text channel resets).
    pub fn reset(&mut self) {
        self.last_char = None;
        self.repeat_count = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normal_prose_never_trips() {
        let mut d = RunawayDetector::new(1024);
        assert_eq!(
            d.feed("Here is a perfectly fine response with no repetition."),
            None
        );
        assert_eq!(
            d.feed(" Even with some emphasis. Even with     spaces."),
            None
        );
    }

    #[test]
    fn long_run_of_same_char_trips_at_threshold() {
        let mut d = RunawayDetector::new(8);
        // First seven 'x' chars are fine.
        assert!(d.feed("xxxxxxx").is_none());
        // Eighth one trips.
        let reason = d.feed("x").expect("eighth x should trip");
        assert!(reason.contains("'x'"));
        assert!(reason.contains("8 times"));
    }

    #[test]
    fn runaway_split_across_deltas_still_trips() {
        let mut d = RunawayDetector::new(5);
        assert!(d.feed("aa").is_none());
        assert!(d.feed("aa").is_none());
        assert!(d
            .feed("a")
            .expect("split runaway must still trip")
            .contains("'a'"));
    }

    #[test]
    fn switching_char_resets_count() {
        let mut d = RunawayDetector::new(4);
        assert!(d.feed("aaa").is_none());
        // Switch to 'b' resets the run.
        assert!(d.feed("b").is_none());
        assert!(d.feed("bb").is_none());
        // Still under threshold (3 b's so far).
        assert!(d.feed("b").expect("4th b trips").contains("'b'"));
    }

    #[test]
    fn reset_clears_state() {
        let mut d = RunawayDetector::new(3);
        assert!(d.feed("aa").is_none());
        d.reset();
        // After reset, two more 'a's should not trip even though
        // total a's seen across the lifetime would be four.
        assert!(d.feed("aa").is_none());
    }

    #[test]
    fn unicode_safe() {
        let mut d = RunawayDetector::new(3);
        // Three identical emoji chars trip.
        let reason = d.feed("🌀🌀🌀").expect("emoji runaway");
        assert!(reason.contains("🌀"));
    }

    #[test]
    fn threshold_is_at_least_one() {
        let d = RunawayDetector::new(0);
        assert_eq!(d.threshold, 1);
    }

    #[test]
    fn single_char_at_threshold_trips() {
        let mut d = RunawayDetector::new(1);
        let reason = d.feed("a").expect("single char at threshold 1 should trip");
        assert!(reason.contains("'a'"));
        assert!(reason.contains("1 times"));
    }

    #[test]
    fn after_trip_reraises_on_every_feed() {
        let mut d = RunawayDetector::new(4);
        assert!(d.feed("aaa").is_none());
        // 4th a trips.
        assert!(d.feed("a").is_some());
        // 5th a: still same char, repeat_count keeps growing — re-trip.
        let reason = d.feed("a").expect("5th a should re-trip");
        assert!(reason.contains("5 times"));
    }
}
