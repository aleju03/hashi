use std::collections::HashMap;
use std::sync::OnceLock;

use super::load::{self, Asset, Combo, Profile};
use super::load::{KEY_IDLE, KEY_PRESSED, NOTE_BODY, NOTE_HEAD, NOTE_TAP};
use super::load::{STAGE_HINT, STAGE_LEFT, STAGE_LIGHT, STAGE_LIGHTING, STAGE_LIGHTING_HOLD, STAGE_RIGHT};

// osu!'s own art (osu-resources' Legacy skin, see assets/osu-default/LICENSE.txt), what the game
// draws where a skin leaves something out
macro_rules! art {
    ($($name:literal),* $(,)?) => {
        [$(($name, include_bytes!(concat!("../../assets/osu-default/", $name, "@2x.png")) as &[u8])),*]
    };
}

const FILES: [(&str, &[u8]); 40] = art!(
    "mania-key1", "mania-key1D", "mania-key2", "mania-key2D", "mania-keyS", "mania-keySD",
    "mania-note1", "mania-note1H", "mania-note1L-0", "mania-note2", "mania-note2H", "mania-note2L-0",
    "mania-noteS", "mania-noteSH", "mania-noteSL-0",
    "mania-stage-left", "mania-stage-right", "mania-stage-hint", "mania-stage-light", "lightingN", "lightingL-0",
    "scorebar-bg", "scorebar-colour", "scorebar-marker",
    "mania-hit300g-0", "mania-hit300", "mania-hit200", "mania-hit100", "mania-hit50", "mania-hit0",
    "score-0", "score-1", "score-2", "score-3", "score-4", "score-5", "score-6", "score-7", "score-8", "score-9",
);

// decoded once, so a sprite keeps its id and the page its copy
fn art(name: &str) -> Option<Asset> {
    static ART: OnceLock<HashMap<&'static str, Option<Asset>>> = OnceLock::new();
    ART.get_or_init(|| FILES.iter().map(|(n, bytes)| (*n, load::embedded(bytes))).collect()).get(name).cloned().flatten()
}

// the art's pixels, for an edit to start from
pub(super) fn raw(name: &str) -> Option<load::Raw> {
    FILES.iter().find(|(n, _)| *n == name).and_then(|(_, bytes)| load::raw_of(bytes))
}

// The profile as the game shows it: what the skin leaves out takes the game's art. Only for drawing,
// so edits and everything that reads the skin's own art never take it for the skin's
pub(super) fn fill(p: &Profile, keys: usize) -> Profile {
    let mut out = p.clone();
    let leaves = &p.leaves;
    out.columns.resize_with(keys.max(out.columns.len()), Default::default);
    for c in 0..keys {
        let s = load::default_suffix(keys, c);
        let notes = leaves.notes.get(c).copied().unwrap_or(0);
        let keys_left = leaves.keys.get(c).copied().unwrap_or(0);
        let column = &mut out.columns[c];
        let take = |slot: &mut Option<Asset>, left: bool, name: String| {
            if slot.is_none() && left {
                *slot = art(&name);
            }
        };
        take(&mut column.tap, notes & NOTE_TAP != 0, format!("mania-note{s}"));
        take(&mut column.head, notes & NOTE_HEAD != 0, format!("mania-note{s}H"));
        take(&mut column.body, notes & NOTE_BODY != 0, format!("mania-note{s}L-0"));
        take(&mut column.key, keys_left & KEY_IDLE != 0, format!("mania-key{s}"));
        take(&mut column.key_down, keys_left & KEY_PRESSED != 0, format!("mania-key{s}D"));
    }

    let stage = &mut out.stage;
    for (slot, bit, name) in [
        (&mut stage.left, STAGE_LEFT, "mania-stage-left"),
        (&mut stage.right, STAGE_RIGHT, "mania-stage-right"),
        (&mut stage.hint, STAGE_HINT, "mania-stage-hint"),
        (&mut stage.light, STAGE_LIGHT, "mania-stage-light"),
        (&mut stage.lighting, STAGE_LIGHTING, "lightingN"),
        (&mut stage.lighting_hold, STAGE_LIGHTING_HOLD, "lightingL-0"),
    ] {
        if slot.is_none() && leaves.stage & bit != 0 {
            *slot = art(name);
        }
    }
    // the bar's three parts come from whichever skin has its background
    if stage.scorebar_bg.is_none() {
        stage.scorebar_bg = art("scorebar-bg");
        stage.scorebar_colour = art("scorebar-colour");
        stage.scorebar_marker = art("scorebar-marker");
        stage.marker_new = true;
    }

    // a profile no skin was read into has no judgements to fill
    if !p.lighting_scales.is_empty() {
        out.judgements.resize(7, None);
        for (j, name) in super::edit::JUDGEMENT_NAMES.iter().enumerate() {
            if out.judgements[j + 1].is_none() {
                out.judgements[j + 1] = art(name);
            }
        }
        out.judgement = out.judgements[1].clone();
    }

    if let Some(overlap) = leaves.combo {
        let own = p.combo.as_ref();
        let digits = (0..10).map(|d| own.and_then(|c| c.digits.get(d).cloned().flatten()).or_else(|| art(&format!("score-{d}")))).collect();
        out.combo = Some(Combo { overlap, digits });
    }
    out
}

// lazer's hit lighting is brightest 80ms in, over frames of at least a 60th of a second that otherwise
// split 170ms between them
pub(super) fn lighting_frame(asset: &Asset) -> &Asset {
    let n = asset.frames.len() + 1;
    let index = (80.0 / (1000.0_f64 / 60.0).max(170.0 / n as f64)).floor() as usize;
    match index.min(n - 1) {
        0 => asset,
        i => &asset.frames[i - 1],
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_default_decodes() {
        for (name, _) in super::FILES {
            assert!(super::art(name).is_some_and(|a| a.image.is_some()), "{name}");
        }
    }
}
