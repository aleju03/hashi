// A finished Etterna play, sent to Mania Tracker as an Etterna play: the chart turned into a .osu
// and a replay of the keys pressed. Etterna writes every press and release of a play to
// Save/InputData as it ends; the judgements are read from its results screen, as it saves the
// score itself only when it closes

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};

use crate::types::{Item, ItemError, Play};
use crate::{log, now_ms, Bridge};

pub(crate) struct Inputs {
    pub chart_key: String,
    pub score_key: String,
    pub rate: f64,
    pub mods: Vec<String>,
    // (column, pressed, seconds in the chart's time)
    pub events: Vec<(usize, bool, f64)>,
    pub mines_hit: u32,
}

// "chartkey scorekey rate offset globaloffset mods seed version", then "column press seconds ..."
// lines, and H, M and X lines for dropped holds, mines hit and misses
pub(crate) fn read_inputs(gz: &[u8]) -> Option<Inputs> {
    let mut text = String::new();
    flate2::read::GzDecoder::new(gz).take(64 << 20).read_to_string(&mut text).ok()?;
    let mut lines = text.lines();
    let head: Vec<&str> = lines.next()?.split_whitespace().collect();
    let rate: f64 = head.get(2)?.parse().ok()?;
    // Etterna's clock runs behind the chart's by the global offset, in real seconds
    let behind = head.get(4).and_then(|g| g.parse::<f64>().ok()).unwrap_or(0.0) * rate;
    let mut out = Inputs {
        chart_key: head.first()?.to_string(),
        score_key: head.get(1)?.to_string(),
        rate,
        mods: head.get(5).map_or(vec![], |m| m.split(',').filter(|m| !m.is_empty()).map(String::from).collect()),
        events: vec![],
        mines_hit: 0,
    };
    for line in lines {
        let f: Vec<&str> = line.split_whitespace().collect();
        match f.first() {
            Some(&"M") => out.mines_hit += 1,
            Some(&"H") | Some(&"X") | None => {}
            Some(col) => {
                let (Ok(col), Some(press), Some(Ok(t))) = (col.parse::<usize>(), f.get(1), f.get(2).map(|t| t.parse::<f64>())) else { continue };
                out.events.push((col, *press == "1", t + behind));
            }
        }
    }
    Some(out)
}

// Etterna's modifiers that change which notes are played. Mirror goes as osu!'s Mirror
const CHANGES_NOTES: [&str; 35] = [
    "AnchorJS", "AttackMines", "Backwards", "Big", "BMRize", "Echo", "Floored", "HoldsToRolls", "HRanShuffle", "IcyWorld", "JackJS", "Left", "Little", "Mines", "NoFakes", "NoHands",
    "NoHolds", "NoJumps", "NoLifts", "NoMines", "NoQuads", "NoRolls", "NoStretch", "Planted", "Quick", "Right", "Shuffle", "Skippy", "SoftShuffle", "Stomp", "SuperShuffle", "Twister", "Wide",
    "Practice", "Autoplay",
];

fn changes_notes(mods: &[String]) -> Option<&str> {
    mods.iter().map(String::as_str).find(|m| CHANGES_NOTES.iter().any(|c| c.eq_ignore_ascii_case(m)))
}

fn mirrored(mods: &[String]) -> bool {
    mods.iter().any(|m| m.eq_ignore_ascii_case("Mirror"))
}

// the columns held. A column can have two keys in Etterna: each press of either hits a note, and
// the column is held until both are up
#[derive(Default)]
pub(crate) struct Held {
    keys: [u8; 32],
    down: u32,
    at: f64,
}

impl Held {
    // the frames a key's change makes: (ms, columns down)
    pub fn change(&mut self, col: usize, press: bool, ms: f64) -> Vec<(f64, u32)> {
        let Some(keys) = self.keys.get_mut(col) else { return vec![] };
        let bit = 1u32 << col;
        let mut out = vec![];
        if press {
            *keys = keys.saturating_add(1);
            if self.down & bit != 0 {
                // let go first, or the press wouldn't show
                out.push(((ms - 1.0).max(self.at).min(ms), self.down & !bit));
            }
            self.down |= bit;
        } else {
            *keys = keys.saturating_sub(1);
            if *keys > 0 || self.down & bit == 0 {
                return out;
            }
            self.down &= !bit;
        }
        self.at = ms;
        out.push((ms, self.down));
        out
    }
}

pub(crate) struct Judged {
    // W1..W5, Miss
    pub judgements: [u32; 6],
    pub max_combo: u32,
    pub let_go: u32,
}

// a stable-format .osr. The judgements are Etterna's: W1 as osu!'s 300g, W2 300, W3 200, W4 100,
// W5 50. Frames are each key change, in the chart's time
pub(crate) fn osr(md5: &str, player: &str, keys: usize, inputs: &Inputs, judged: &Judged, played_at_ms: i64) -> Vec<u8> {
    let mut events: Vec<&(usize, bool, f64)> = inputs.events.iter().filter(|e| e.0 < keys && e.2.is_finite()).collect();
    events.sort_by(|a, b| a.2.total_cmp(&b.2));
    let mut last = 0i64;
    let mut frames = String::new();
    let mut held = Held::default();
    for (col, press, t) in events {
        for (at, down) in held.change(*col, *press, t * 1000.0) {
            let at = at.round() as i64;
            frames += &format!("{}|{down}|0|0,", at - last);
            last = at;
        }
    }
    frames += "-12345|0|0|0,";

    let mut packed = vec![];
    let options = lzma_rs::compress::Options { unpacked_size: lzma_rs::compress::UnpackedSize::WriteToHeader(Some(frames.len() as u64)) };
    lzma_rs::lzma_compress_with_options(&mut frames.as_bytes(), &mut packed, &options).expect("compressing to memory");

    let string = |out: &mut Vec<u8>, s: &str| {
        out.push(0x0b);
        let mut n = s.len();
        loop {
            let byte = (n & 0x7f) as u8;
            n >>= 7;
            out.push(if n > 0 { byte | 0x80 } else { byte });
            if n == 0 {
                break;
            }
        }
        out.extend_from_slice(s.as_bytes());
    };
    let [w1, w2, w3, w4, w5, miss] = judged.judgements.map(|c| c.min(u16::MAX as u32) as u16);
    let mut out = vec![3u8];
    out.extend_from_slice(&20230621i32.to_le_bytes());
    string(&mut out, md5);
    string(&mut out, player);
    string(&mut out, &crate::replays::md5_hex(frames.as_bytes()));
    // 300, 100, 50, 300g, 200, miss
    for c in [w2, w4, w5, w1, w3, miss] {
        out.extend_from_slice(&c.to_le_bytes());
    }
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&(judged.max_combo.min(u16::MAX as u32) as u16).to_le_bytes());
    out.push((miss == 0 && judged.let_go == 0) as u8);
    // osu!'s Mirror: the presses are as played, and the chart is mirrored to judge them
    let mods: i32 = if mirrored(&inputs.mods) { 1 << 30 } else { 0 };
    out.extend_from_slice(&mods.to_le_bytes());
    out.push(0);
    out.extend_from_slice(&((played_at_ms + 62_135_596_800_000) * 10_000).to_le_bytes());
    out.extend_from_slice(&(packed.len() as i32).to_le_bytes());
    out.extend_from_slice(&packed);
    out.extend_from_slice(&0i64.to_le_bytes());
    out
}

// Etterna's timing window scale, J4 being 1, as its settings were last saved. It plays J1 to J3 as J4
pub(crate) fn judge_scale(root: &Path) -> Option<f64> {
    preference(root, "TimingWindowScale").filter(|s| *s > 0.0).map(|s| s.min(1.0))
}

pub(crate) fn global_offset(root: &Path) -> Option<f64> {
    preference(root, "GlobalOffsetSeconds")
}

fn preference(root: &Path, key: &str) -> Option<f64> {
    let prefs = std::fs::read_to_string(root.join("Save").join("Preferences.ini")).ok()?;
    prefs.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix('='))?.trim().parse().ok()
}

pub(crate) fn judge_of(scale: f64) -> Option<u32> {
    let scales = [1.5, 1.33, 1.16, 1.0, 0.84, 0.66, 0.5, 0.33, 0.2];
    (1..=9).min_by(|a, b| (scales[*a as usize - 1] - scale).abs().total_cmp(&(scales[*b as usize - 1] - scale).abs()))
}

pub(crate) const WIFE3_MISS: f64 = -5.5;

// a tap's points out of 2, Etterna's wife3 at a judge's scale
pub(crate) fn wife3(offset_ms: f64, scale: f64) -> f64 {
    let ms = offset_ms.abs();
    let ridic = 5.0 * scale;
    let max_boo = 180.0 * scale;
    let zero = 65.0 * scale.powf(0.75);
    let dev = 22.7 * scale.powf(0.75);
    if ms <= ridic {
        2.0
    } else if ms <= zero {
        2.0 * erf((zero - ms) / dev)
    } else if ms <= max_boo {
        (ms - zero) * WIFE3_MISS / (max_boo - zero)
    } else {
        WIFE3_MISS
    }
}

// Abramowitz and Stegun 7.1.26, to 1.5e-7
fn erf(x: f64) -> f64 {
    let t = 1.0 / (1.0 + 0.3275911 * x.abs());
    let y = 1.0 - ((((1.061405429 * t - 1.453152027) * t + 1.421413741) * t - 0.284496736) * t + 0.254829592) * t * (-x * x).exp();
    y.copysign(x)
}

fn player_name(root: &Path) -> String {
    let xml = super::find(root).ok().and_then(|i| std::fs::read_to_string(i.profile.join("Etterna.xml")).ok()).unwrap_or_default();
    xml.split_once("<DisplayName>").and_then(|(_, r)| r.split_once("</DisplayName>")).map(|(n, _)| n.trim().to_string()).unwrap_or_default()
}

// Etterna's own result for each note, Save/ReplaysV2/<scorekey> as it wrote it, gzipped and in base64
fn replay_v2(root: &Path, score_key: &str) -> Option<String> {
    use base64::Engine;
    use std::io::Write;
    if !score_key.starts_with('S') || !score_key[1..].chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let bytes = crate::read_capped_sync(&root.join("Save").join("ReplaysV2").join(score_key), crate::MAX_REPLAY_BYTES).ok()?;
    let mut gz = flate2::write::GzEncoder::new(vec![], flate2::Compression::default());
    gz.write_all(&bytes).ok()?;
    Some(base64::engine::general_purpose::STANDARD.encode(gz.finish().ok()?))
}

// the play's input file: written as the play ends, for its chart, after it started
fn input_file(root: &Path, chart_key: &str, since_ms: i64) -> Option<(PathBuf, Inputs, i64)> {
    let dir = root.join("Save").join("InputData");
    let mut fresh: Vec<(PathBuf, i64)> = std::fs::read_dir(&dir)
        .ok()?
        .filter_map(Result::ok)
        .filter_map(|e| {
            let at = e.metadata().ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as i64;
            (at >= since_ms).then(|| (e.path(), at))
        })
        .collect();
    fresh.sort_by_key(|f| -f.1);
    fresh.into_iter().find_map(|(path, at)| {
        let inputs = read_inputs(&crate::read_capped_sync(&path, crate::MAX_REPLAY_BYTES).ok()?)?;
        (inputs.chart_key == chart_key).then_some((path, inputs, at))
    })
}

pub(crate) struct Prepared {
    pub label: String,
    pub artist: String,
    pub title: String,
    pub osu: String,
    pub md5: String,
    pub replay: Vec<u8>,
    pub etterna: Value,
    pub input_path: PathBuf,
    pub chart_path: PathBuf,
    pub played_at: i64,
    pub player: String,
    pub difficulty: &'static str,
    pub keys: usize,
    pub rate: f64,
    pub wife: Option<f64>,
    pub mirrored: bool,
}

// wife% from a play Hashi read: once the results are saved Etterna keeps the final score, a fraction,
// where the points were
pub(crate) fn wife_percent(play: &Value) -> Option<f64> {
    let (p, max) = (play.get("wife_points")?.as_f64()?, play.get("wife_max")?.as_f64()?);
    if max <= 0.0 {
        return None;
    }
    let wife = if (0.0..=1.0).contains(&p) && max > 2.0 { p * 100.0 } else { p / max * 100.0 };
    Some((wife.min(100.0) * 10_000.0).round() / 10_000.0)
}

// the play's .osu, replay and facts, or why it isn't sent
pub(crate) fn prepare(root: &Path, eval: &Value, since_ms: i64, wait: bool) -> Result<Prepared, String> {
    let s = |p: &str| eval.pointer(p).and_then(Value::as_str).unwrap_or_default().to_string();
    let n = |p: &str| eval.pointer(p).and_then(Value::as_u64).unwrap_or(0);
    let difficulty = crate::game::etterna_difficulty(eval).unwrap_or("Edit");
    let label = format!("{} - {} [{difficulty}]", s("/song/artist"), s("/song/title"));
    if eval.pointer("/play/failed").and_then(Value::as_bool) == Some(true) {
        return Err("failed".into());
    }
    if eval.pointer("/play/used_autoplay").and_then(Value::as_bool) == Some(true) {
        return Err("autoplay was on".into());
    }
    let keys = n("/chart/keys") as usize;
    // Etterna writes the file as the results come up
    let mut found = None;
    for _ in 0..if wait { 20 } else { 1 } {
        found = input_file(root, &s("/chart/key"), since_ms);
        if found.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    let (input_path, inputs, played_at) = found.ok_or("no input data for the play")?;
    if let Some(m) = changes_notes(&inputs.mods) {
        return Err(format!("played with {m}"));
    }
    let chart_path = super::song_file(root, &s("/song/file")).ok_or("chart file not found")?;
    if super::songs::is_cut(&chart_path) {
        return Err("a cut made here".into());
    }
    let bytes = crate::read_capped_sync(&chart_path, crate::MAX_CHART_BYTES).map_err(|_| "chart unreadable")?;
    let extension = chart_path.extension().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
    let want = super::chart::Wanted { keys, difficulty, meter: eval.pointer("/chart/meter").and_then(Value::as_i64).unwrap_or(0) };
    let osu = super::chart::to_osu(&String::from_utf8_lossy(&bytes), &extension, &want).ok_or("chart not converted")?;

    let judgements: Vec<u32> = eval.pointer("/play/judgements").and_then(Value::as_array).map(|a| a.iter().map(|v| v.as_u64().unwrap_or(0) as u32).collect()).unwrap_or_default();
    let judgements = <[u32; 6]>::try_from(judgements).map_err(|_| "no judgements")?;
    // every note judged, or it was left before the end
    let notes = crate::beatmap::parse_chart(&osu).map_or(0, |c| c.notes.len()) as u32;
    let total: u32 = judgements.iter().sum();
    if total != notes {
        return Err(format!("{total} of {notes} notes judged"));
    }
    let judged = Judged { judgements, max_combo: n("/play/max_combo") as u32, let_go: n("/play/holds_let_go") as u32 };
    let md5 = crate::replays::md5_hex(osu.as_bytes());
    let player = player_name(root);
    let replay = osr(&md5, &player, keys, &inputs, &judged, played_at);
    let wife = eval.get("play").and_then(wife_percent).ok_or("no wife%")?;
    let rate = (inputs.rate * 100.0).round() / 100.0;
    // what Mania Tracker takes
    if !(0.7..=3.0).contains(&rate) || ((rate * 20.0).round() - rate * 20.0).abs() > 1e-6 {
        return Err(format!("played at {rate}x"));
    }
    let version = eval.get("version").and_then(Value::as_str).and_then(|v| v.split_whitespace().next()).unwrap_or_default();
    // the settings on disk can be behind the ones the play ran with
    let scale = eval.pointer("/play/timing_scale").and_then(Value::as_f64).filter(|s| *s > 0.0).or_else(|| judge_scale(root));
    let mut etterna = json!({
        "rate": rate,
        "chart_key": inputs.chart_key,
        "score_key": inputs.score_key,
        "wife": wife,
        "judge": scale.and_then(judge_of).unwrap_or(4),
        "holds": { "held": n("/play/holds_held"), "let_go": n("/play/holds_let_go"), "missed": n("/play/holds_missed") },
        "mines_hit": inputs.mines_hit,
        "etterna_version": version,
        "mods": if mirrored(&inputs.mods) { vec!["Mirror"] } else { vec![] },
    });
    if let Some(v2) = replay_v2(root, &inputs.score_key) {
        etterna["replay_v2"] = json!(v2);
    }
    Ok(Prepared { label, artist: s("/song/artist"), title: s("/song/title"), osu, md5, replay, etterna, input_path, chart_path, played_at, player, difficulty, keys, rate, wife: Some(wife), mirrored: mirrored(&inputs.mods) })
}

// Etterna went from a play to its results: `eval` is what the reader read there
pub(crate) async fn finished(b: &Arc<Bridge>, eval: Value, since_ms: i64) {
    let Some(root) = super::locate() else { return log!("etterna: skip (Etterna's folder not found)") };
    let song = eval.pointer("/song/title").and_then(Value::as_str).unwrap_or_default().to_string();
    let p = match tokio::task::spawn_blocking(move || prepare(&root, &eval, since_ms, true)).await {
        Ok(Ok(p)) => p,
        Ok(Err(why)) => return log!("etterna: skip ({why}): {song}"),
        Err(_) => return,
    };
    let label = p.label.clone();
    let (mut replay_blob, mut chart_blob) = match (crate::replays::keep_blob(b, &p.replay).await, crate::replays::keep_blob(b, p.osu.as_bytes()).await) {
        (Ok(r), Ok(c)) => (r, c),
        (Err(e), _) | (_, Err(e)) => return log!("etterna: couldn't keep the play ({e}): {label}"),
    };
    replay_blob.source = Some(p.input_path.to_string_lossy().into_owned());
    replay_blob.played_at = Some(crate::iso_from_ms(p.played_at));
    chart_blob.md5 = Some(p.md5.clone());
    chart_blob.source = Some(p.chart_path.to_string_lossy().into_owned());

    {
        let mut st = b.st();
        // the same play from another reading of the results
        if st.queue.items.iter().any(|i| i.play.etterna.as_ref().and_then(|e| e.get("score_key")) == p.etterna.get("score_key")) {
            return;
        }
        let binding = crate::game::binding(&st);
        let kept = st.sends_no_plays();
        let unbound = binding.is_none() && !kept;
        let live = st.reader.etterna_live();
        st.queue.items.push(Item {
            id: format!("cbt-{}", uuid::Uuid::new_v4()),
            session_id: b.session_id.clone(),
            captured_at: crate::iso_now(),
            detected_at_ms: now_ms(),
            binding,
            play: Play {
                client: Some("etterna".into()),
                beatmap_md5: p.md5.clone(),
                artist: json!(p.artist),
                title: json!(p.title),
                version: json!(p.difficulty),
                set: Value::Null,
                keys: json!(p.keys),
                cover: None,
                chart_file: Some(p.chart_path.to_string_lossy().into_owned()),
                audio_file: None,
                mods: if p.mirrored { "Mirror".into() } else { String::new() },
                rate: (p.rate != 1.0).then_some(p.rate),
                player_name: json!(p.player),
                score: Value::Null,
                accuracy: p.wife.map_or(Value::Null, |w| json!(w)),
                result_created_at: Value::Null,
                etterna: Some(p.etterna.clone()),
            },
            phase: if kept { "kept".into() } else if unbound { "unbound".into() } else { "send".into() },
            replay: Some(replay_blob),
            chart: Some(chart_blob),
            submission_id: None,
            receipt: None,
            chart_sent: false,
            error: if unbound { ItemError::new("not_connected", "Not connected when this play finished.") } else { None },
            attempts: 0,
            next_attempt_at: 0,
            chart_needed: None,
            poll_delay: None,
            held_from: None,
            on_hold: false,
            practice: false,
            kept,
            live,
        });
    }
    log!("etterna: finished {label}{}", if p.rate != 1.0 { format!(" at {}x", p.rate) } else { String::new() });
    b.save_queue().await;
    b.broadcast();
    crate::queue::wake_queue(b, 0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn gz(text: &str) -> Vec<u8> {
        let mut e = flate2::write::GzEncoder::new(vec![], flate2::Compression::default());
        e.write_all(text.as_bytes()).unwrap();
        e.finish().unwrap()
    }

    const LOG: &str = "Xabc S123 1.100000 0.200000 0.000000 C800,Mirror,Reverse 42 3\n0 1 -1.000000 0 0.000000 1 0\n3 1 0.500000 48 0.010000 1 0\n0 0 0.600000 0 0.000000 1 0\n3 0 0.700000 48 0.000000 1 0\nH 96 1\nM 144 2\nX 1 192 1 0\n";

    #[test]
    fn input_data_is_read() {
        let i = read_inputs(&gz(LOG)).unwrap();
        assert_eq!((i.chart_key.as_str(), i.score_key.as_str(), i.rate), ("Xabc", "S123", 1.1));
        assert_eq!(i.mods, ["C800", "Mirror", "Reverse"]);
        assert_eq!(i.events, [(0, true, -1.0), (3, true, 0.5), (0, false, 0.6), (3, false, 0.7)]);
        assert_eq!(i.mines_hit, 1);
        assert_eq!(changes_notes(&i.mods), None);
        assert_eq!(changes_notes(&["C800".into(), "Shuffle".into()]), Some("Shuffle"));
    }

    #[test]
    fn replay_reads_back() {
        let i = read_inputs(&gz(LOG)).unwrap();
        let judged = Judged { judgements: [10, 5, 3, 2, 1, 4], max_combo: 12, let_go: 0 };
        let bytes = osr("0123456789abcdef0123456789abcdef", "me", 4, &i, &judged, 1_700_000_000_000);
        let head = crate::osr::parse_osr(&bytes).unwrap();
        assert_eq!((head.mode, head.beatmap_md5.as_deref(), head.player_name.as_deref()), (3, Some("0123456789abcdef0123456789abcdef"), Some("me")));
        assert_eq!(head.played_at, 1_700_000_000_000);
        let r = crate::osr::parse_replay(&bytes).unwrap();
        // 300, 100, 50, 300g, 200, miss
        assert_eq!(r.counts, [5, 2, 1, 10, 3, 4]);
        // mirrored: the presses as played, with osu!'s Mirror on
        assert_eq!(r.rows, [(-1000.0, 1.0, 0.0), (1500.0, 9.0, 0.0), (100.0, 8.0, 0.0), (100.0, 0.0, 0.0)]);
        assert_eq!(head.mods, 1 << 30);
    }

    #[test]
    fn presses_go_by_the_chart_under_a_global_offset() {
        // a note at 2 s hit 10 ms late, at 1.5x with the offset at 100 ms: Etterna's clock has the note at 1.85
        let log = "Xabc S123 1.500000 0.200000 0.100000 C800 42 3\n0 1 1.865000 96 0.010000 1 0\n0 0 1.900000 96 0.033333 1 0\n";
        let i = read_inputs(&gz(log)).unwrap();
        let ms: Vec<i64> = i.events.iter().map(|e| (e.2 * 1000.0).round() as i64).collect();
        assert_eq!(ms, [2015, 2050]);
    }

    #[test]
    fn two_keys_on_a_column_are_each_a_press() {
        let frames = |changes: &[(usize, bool, f64)]| {
            let mut held = Held::default();
            changes.iter().flat_map(|c| held.change(c.0, c.1, c.2)).collect::<Vec<_>>()
        };
        // the second key lets the column go just before it, and it stays held until both are up
        assert_eq!(frames(&[(0, true, 10.0), (0, true, 30.0), (0, false, 50.0), (0, false, 70.0)]), [(10.0, 1), (29.0, 0), (30.0, 1), (70.0, 0)]);
        // not before the frame ahead of it
        assert_eq!(frames(&[(0, true, 10.0), (1, true, 29.5), (0, true, 30.0)]), [(10.0, 1), (29.5, 3), (29.5, 2), (30.0, 3)]);
        assert_eq!(frames(&[(0, true, 10.0), (0, true, 10.0)]), [(10.0, 1), (10.0, 0), (10.0, 1)]);
        // a key held from before the play
        assert_eq!(frames(&[(0, false, 5.0), (0, true, 10.0), (0, false, 20.0)]), [(10.0, 1), (20.0, 0)]);
    }
}

#[cfg(test)]
mod wife {
    #[test]
    fn saved_results_keep_the_score_where_the_points_were() {
        let w = |p: f64, m: f64| super::wife_percent(&serde_json::json!({ "wife_points": p, "wife_max": m }));
        assert_eq!(w(3644.0966796875, 4274.0), Some(85.262));
        assert_eq!(w(0.8526197075843811, 4274.0), Some(85.262));
        assert_eq!(w(-30.0, 100.0), Some(-30.0));
        assert_eq!(w(1.0, 0.0), None);
    }

    #[test]
    fn wife3_curve() {
        let w = super::wife3;
        assert_eq!(w(3.0, 1.0), 2.0);
        assert_eq!(w(-200.0, 1.0), super::WIFE3_MISS);
        assert!(w(65.0, 1.0).abs() < 1e-6);
        // J4 at 20 ms: 2 * erf(45 / 22.7)
        assert!((w(20.0, 1.0) - 1.9897).abs() < 1e-3);
        assert!(w(30.0, 0.5) < w(30.0, 1.0));
    }
}
