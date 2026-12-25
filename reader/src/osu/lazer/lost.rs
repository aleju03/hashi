// a lazer that's read but not the screen it's on, so no play is seen starting or ending. looking for
// the game again is what restarting Hashi does, and it can mean going through all of its memory, so
// each time it doesn't help the next one waits longer
use std::time::{Duration, Instant};

use super::fields::UNMAPPED_SCREEN_SUFFIX;
use super::types::Attach;

// a lazer that's starting has no screen for several seconds either
const WAITS: [Duration; 4] = [Duration::from_secs(10), Duration::from_secs(15), Duration::from_secs(30), Duration::from_secs(60)];

// why the frame has no screen
pub fn unread_screen(gaps: &[String]) -> Option<&str> {
    gaps.iter().find_map(|gap| gap.strip_prefix("state.name:"))
}

// the type of a screen that was read and isn't one of ours, which looking again wouldn't change
pub fn unknown_screen(why: &str) -> Option<&str> {
    why.strip_suffix(UNMAPPED_SCREEN_SUFFIX)?.strip_suffix('-')
}

#[derive(Debug, Default)]
pub struct LostScreen {
    since: Option<Instant>,
    failed: usize,
    // over this lazer's whole run, for the log
    pub looked: u32,
    pub moved: u32,
}

impl LostScreen {
    // whether to look for the game again now
    pub fn due(&mut self, gaps: &[String], now: Instant) -> bool {
        if unread_screen(gaps).is_none_or(|why| unknown_screen(why).is_some()) {
            (self.since, self.failed) = (None, 0);
            return false;
        }
        let since = *self.since.get_or_insert(now);
        if now.duration_since(since) < WAITS[self.failed.min(WAITS.len() - 1)] {
            return false;
        }
        self.failed += 1;
        self.looked += 1;
        true
    }

    // the next wait counts from the end of a look, which can take a while itself
    pub fn looked_until(&mut self, now: Instant) {
        self.since = Some(now);
    }
}

// what could have gone wrong, for the log
pub fn details(attach: &Attach, screen_stack: Option<u64>) -> String {
    let missing = match attach.live_missing.len() {
        0 => String::new(),
        _ => format!(", missing {}", attach.live_missing.iter().take(3).cloned().collect::<Vec<_>>().join(", ")),
    };
    let stack = screen_stack.map_or("none".to_string(), |at| format!("{at:#x}"));
    format!("{} offsets, {} modules, game at {:#x}, screens at {stack}{missing}", attach.origin.as_str(), attach.modules.len(), attach.game_base)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lost_screen_is_looked_for_less_and_less_often() {
        let mut lost = LostScreen::default();
        let start = Instant::now();
        let gaps = vec!["play.mods:read".to_string(), "state.name:read-Stack._size".to_string()];
        let looks: Vec<u64> = (0..300)
            .filter(|s| {
                let now = start + Duration::from_secs(*s);
                let due = lost.due(&gaps, now);
                if due {
                    lost.looked_until(now);
                }
                due
            })
            .collect();
        assert_eq!(looks, [10, 25, 55, 115, 175, 235, 295]);
        assert_eq!(lost.looked, 7);
        // read again: the next time it's lost starts over
        assert!(!lost.due(&[], start + Duration::from_secs(300)));
        assert!(!lost.due(&gaps, start + Duration::from_secs(301)));
        assert!(!lost.due(&gaps, start + Duration::from_secs(310)));
        assert!(lost.due(&gaps, start + Duration::from_secs(311)));
    }

    #[test]
    fn a_screen_that_was_read_is_never_looked_for() {
        let mut lost = LostScreen::default();
        let start = Instant::now();
        let gaps = vec![format!("state.name:osu.Game.Screens.Import.FileImportScreen-{UNMAPPED_SCREEN_SUFFIX}")];
        assert_eq!(unread_screen(&gaps).and_then(unknown_screen), Some("osu.Game.Screens.Import.FileImportScreen"));
        assert!((0..300).all(|s| !lost.due(&gaps, start + Duration::from_secs(s))));
    }
}
