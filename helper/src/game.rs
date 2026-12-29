use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};

use crate::types::{Binding, Cover, Item, Play};
use crate::{iso_now, log, now_ms, replays, Bridge, AUTOMATED_MODS};

// lazer showed song select for ~300ms between a score's results and its replay
const FROM_RESULTS_MS: i64 = 3000;
// song time this far before a finished play's last note means a new attempt or song select's preview
const RESTART_GAP_MS: f64 = 5000.0;

#[derive(Clone)]
pub(crate) struct Beatmap {
    md5: Option<String>,
    artist: Value,
    title: Value,
    version: Value,
    set: Value,
    keys: Value,
}

#[derive(Clone)]
pub(crate) struct LastPlay {
    client: String,
    mode: Value,
    mods: Value,
    // "playing" or "watching_replay"
    whose: &'static str,
    beatmap: Beatmap,
    // lazer gives paths relative to files/, by hash
    chart_file: Option<String>,
    audio_file: Option<String>,
    // relative to Songs (or files/ on lazer), for the cover in the ui
    cover: Option<Cover>,
    // past the last note: quitting partway saves no score
    completed: bool,
    // read from its start to well into it, enough once lazer shows its results
    through: bool,
    // where it was last read, for the log of one that isn't counted: the song's time, the last note's
    // and the judgements
    read: (f64, f64, Option<(u64, u64)>),
    started_at: i64,
    // the play's accuracy by column and hand so far
    live: Option<Value>,
}

pub(crate) struct PendingFinish {
    since: i64,
    play: LastPlay,
    viewed: Option<String>,
    stale: Option<String>,
    // stable's retry count went up since the results before: the same results are a new attempt
    retried: bool,
}

// blocked: { fix } when osu! runs but the system won't let hashi-reader read it, fix null on windows
pub(crate) struct ReaderState {
    pub connected: bool,
    pub osu: bool,
    pub client: Option<String>,
    pub state: Option<String>,
    pub player: Option<String>,
    // the mania map selected or being played, for its leaderboard
    pub map: Option<Value>,
    // its background, for the overlay
    pub map_cover: Option<Cover>,
    pub blocked: Option<Blocked>,
    // what a running Etterna shows, as the reader read it
    pub etterna: Option<Value>,
    // when the Etterna song being played started
    etterna_since: Option<i64>,
    // its taps so far by column, and those as the overlay shows them
    ett_lanes: Option<EttLanes>,
    ett_live: Option<Value>,
    // the chart selected in Etterna as an .osu, once it's converted, and the key it's being converted for
    pub ett_chart: Option<Arc<EttChart>>,
    ett_chart_for: Option<String>,
    // the chart as this play has it, modifiers applied: its .osu and md5, for the chart key it's of
    pub ett_played: Option<Arc<EttPlayed>>,
    // when the reader last read Etterna
    pub ett_read_at: i64,
    // what the log last said of Etterna: read, which build couldn't be, or nothing while it's closed
    ett_logged: Option<String>,
    // the restart a setup waits on, as the window was last told: it's set apart from what's read
    ett_restart_shown: bool,
    // the play's accuracy so far by column, finger and hand
    live: Option<Value>,
    live_sent_at: i64,
    // changed since it was last sent
    live_unsent: bool,
    // where the song is, as last sent: [osu!, Etterna] each, None outside a play, else whether it's paused
    clock_paused: [Option<bool>; 2],
    clock_sent_at: [i64; 2],
    ett_music_ms: Option<i64>,
    // Etterna's global offset, from its settings until a press near a note gives the one in use
    pub ett_behind_ms: f64,
    ett_behind_read: bool,
    pub lazer_files_dir: PathBuf,
    // stable's folder and its Songs, wherever it's installed
    pub stable_dirs: Option<(PathBuf, PathBuf)>,
    // the skin's folder name, stable's
    pub skin: Option<String>,
    // as the reader last reported them, a wine drive other than Z: is looked up on disk
    pub(crate) stable_folders: Option<(String, String)>,
    pub last_frame_at: i64,
    pub last_frame: Option<Value>,
    prev_state: Option<String>,
    last_play: Option<LastPlay>,
    last_result_shown: Option<String>,
    viewed_result: Option<String>,
    // stable's retry count, as last seen in play and as it was at the last results shown
    play_retries: Option<i64>,
    results_retries: Option<i64>,
    // the results up are from a play finished here, a retry starts from those. not by result_key,
    // what's read for them can change while they're up
    own_results: bool,
    // started from the results of some other score: stable's local scores open there first
    pub replay: bool,
    // the play is in torii, whose results are drawn over the player and so still read as play
    torii: bool,
    // the attempt's song time was seen before its first note. lazer always starts play before it,
    // so play that doesn't is something else: torii's song select preview, a moment of play on
    // lazer's results
    saw_start: bool,
    // the attempt was read with notes left: the judgements of the one before stay up while the next loads
    saw_unjudged: bool,
    // how far into the song the attempt was read
    furthest: f64,
    results_left_at: i64,
    play_started_at: i64,
    pending_finish: Option<PendingFinish>,
}

impl ReaderState {
    pub fn new(lazer_files_dir: PathBuf) -> Self {
        ReaderState {
            connected: false,
            osu: false,
            client: None,
            state: None,
            player: None,
            map: None,
            map_cover: None,
            blocked: None,
            etterna: None,
            etterna_since: None,
            ett_lanes: None,
            ett_live: None,
            ett_chart: None,
            ett_chart_for: None,
            ett_played: None,
            ett_read_at: 0,
            ett_logged: None,
            ett_restart_shown: false,
            live: None,
            live_sent_at: 0,
            live_unsent: false,
            clock_paused: [None; 2],
            clock_sent_at: [0; 2],
            ett_music_ms: None,
            ett_behind_ms: 0.0,
            ett_behind_read: false,
            lazer_files_dir,
            stable_dirs: None,
            skin: None,
            stable_folders: None,
            last_frame_at: 0,
            last_frame: None,
            prev_state: None,
            last_play: None,
            last_result_shown: None,
            viewed_result: None,
            play_retries: None,
            results_retries: None,
            own_results: false,
            replay: false,
            torii: false,
            saw_start: false,
            saw_unjudged: false,
            furthest: 0.0,
            results_left_at: 0,
            play_started_at: 0,
            pending_finish: None,
        }
    }

    pub fn public(&self) -> Value {
        json!({
            "connected": self.connected,
            "osu": self.osu,
            "client": self.client,
            "state": self.state,
            "player": self.player,
            "map": self.map,
            "blocked": self.blocked.as_ref().map(|Blocked { fix }| json!({ "fix": fix })),
            "live": self.live,
            "etterna": self.etterna.as_ref().map(|e| {
                let mut v = etterna_public(e);
                if v["screen"] == "play" || v["screen"] == "results" {
                    v["live"] = json!(self.ett_live);
                }
                v
            }),
        })
    }

    pub fn etterna_live(&self) -> Option<Value> {
        self.ett_live.clone()
    }

    fn gone(&mut self) {
        self.osu = false;
        self.client = None;
        self.state = None;
        self.player = None;
        self.map = None;
        self.map_cover = None;
        self.live = None;
    }
}

// a line for the log whenever it changes: which Etterna is read, or why it can't be
fn etterna_log(e: &Value) -> String {
    let s = |k: &str| e.get(k).and_then(Value::as_str).unwrap_or("?");
    match e.get("unread").and_then(Value::as_str) {
        Some("version") => {
            let reads: Vec<&str> = e.get("reads").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect();
            let release = e.get("release").and_then(Value::as_str).map(|r| format!("{r} ({}) ", s("standing"))).unwrap_or_default();
            format!("etterna: {release}build {} at {} can't be read, only {}", s("build"), s("exe"), reads.join(", "))
        }
        Some(why) => format!("etterna: open but can't be read ({why})"),
        None => format!("etterna: reading {} at {}", s("version"), s("exe")),
    }
}

// what the window shows of Etterna: the screen, and the song on it
fn etterna_public(e: &Value) -> Value {
    if let Some(why) = e.get("unread") {
        return json!({ "unread": why, "reads": e.get("reads"), "release": e.get("release"), "standing": e.get("standing"), "restart": crate::etterna::app::restart_pending() });
    }
    let name = e.get("screen").and_then(Value::as_str).unwrap_or("");
    let screen = match name {
        "ScreenSelectMusic" | "ScreenNetSelectMusic" => "select",
        "ScreenStageInformation" => "loading",
        _ if name.contains("Gameplay") => "play",
        _ if name.contains("Evaluation") => "results",
        _ => "menu",
    };
    json!({
        "screen": screen,
        "title": e.pointer("/song/title"),
        "artist": e.pointer("/song/artist"),
        "chart": e.pointer("/chart/key"),
        "keys": e.pointer("/chart/keys"),
        "difficulty": etterna_difficulty(e),
        "rate": etterna_rate(e),
        // a build with the watcher works as the newest does, and isn't asked to update
        "update": e.get("update").filter(|_| !e.get("version").and_then(Value::as_str).is_some_and(crate::etterna::watcher_in)),
        "restart": crate::etterna::app::restart_pending(),
    })
}

// an Etterna play's taps by column
struct EttLanes {
    scale: f64,
    columns: Vec<EttLane>,
}

#[derive(Clone, Default)]
struct EttLane {
    points: f64,
    taps: u32,
    // W1..W5, Miss
    counts: [u32; 6],
}

// a tap's judgement at a judge's scale, 0 for W1 to 5 for a miss
fn ett_judgement(offset_ms: Option<f64>, scale: f64) -> usize {
    let Some(ms) = offset_ms.map(f64::abs) else { return 5 };
    [22.5, 45.0, 90.0, 135.0].iter().position(|w| ms <= w * scale).unwrap_or(4)
}

pub(crate) struct EttChart {
    pub key: String,
    // the chart's rows to its times, for Etterna's judgements on the .osu's timeline
    pub clock: Option<Arc<crate::etterna::chart::RowClock>>,
    pub path: PathBuf,
    pub keys: usize,
    pub difficulty: &'static str,
    pub meter: i64,
    pub md5: String,
    pub osu: String,
    pub music: Option<PathBuf>,
    pub creator: Option<String>,
    pub version: Option<String>,
}

// Etterna is the game being played, or osu! isn't open: the page's etternaShown
pub(crate) struct EttPlayed {
    pub key: String,
    pub md5: String,
    pub osu: String,
}

// the notes the reader read as the play loaded, as an .osu on the chart's timing
fn played(chart: &EttChart, notes: &Value) -> Option<EttPlayed> {
    let tracks: Vec<Vec<(i64, u32, i64)>> = notes.as_array()?.iter().map(|t| {
        t.as_array().into_iter().flatten().filter_map(|n| Some((n.get(0)?.as_i64()?, n.get(1)?.as_u64()? as u32, n.get(2)?.as_i64()?))).collect()
    }).collect();
    let text = String::from_utf8_lossy(&crate::read_capped_sync(&chart.path, crate::MAX_CHART_BYTES).ok()?).into_owned();
    let extension = chart.path.extension().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
    let want = crate::etterna::chart::Wanted { keys: chart.keys, difficulty: chart.difficulty, meter: chart.meter };
    let osu = crate::etterna::chart::played_osu(&text, &extension, &want, &tracks)?;
    Some(EttPlayed { key: chart.key.clone(), md5: crate::replays::md5_hex(osu.as_bytes()), osu })
}

pub(crate) fn etterna_active(s: &crate::State) -> bool {
    let Some(e) = s.reader.etterna.as_ref().filter(|e| e.get("unread").is_none()) else { return false };
    let screen = e.get("screen").and_then(Value::as_str).unwrap_or("");
    !s.reader.osu || screen.contains("Gameplay") || screen == "ScreenStageInformation"
}

// the chart's .osu, the same one a play of it is sent with, its song and who made it
fn convert_selected(e: &Value) -> Option<EttChart> {
    let key = e.pointer("/chart/key")?.as_str()?.to_string();
    let path = crate::etterna::song_file(&crate::etterna::locate()?, e.pointer("/song/file")?.as_str()?)?;
    let bytes = crate::read_capped_sync(&path, crate::MAX_CHART_BYTES).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let extension = path.extension().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
    let osu = if extension.eq_ignore_ascii_case("osu") {
        text.to_string()
    } else {
        let want = crate::etterna::chart::Wanted {
            keys: e.pointer("/chart/keys").and_then(Value::as_u64).unwrap_or(0) as usize,
            difficulty: etterna_difficulty(e).unwrap_or("Edit"),
            meter: e.pointer("/chart/meter").and_then(Value::as_i64).unwrap_or(0),
        };
        crate::etterna::chart::to_osu(&text, &extension, &want)?
    };
    let clock = (!extension.eq_ignore_ascii_case("osu")).then(|| {
        let want = crate::etterna::chart::Wanted {
            keys: e.pointer("/chart/keys").and_then(Value::as_u64).unwrap_or(0) as usize,
            difficulty: etterna_difficulty(e).unwrap_or("Edit"),
            meter: e.pointer("/chart/meter").and_then(Value::as_i64).unwrap_or(0),
        };
        crate::etterna::chart::row_clock(&text, &extension, &want).map(Arc::new)
    }).flatten();
    let field = |name: &str| osu.lines().find_map(|l| l.strip_prefix(name)).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    let dir = path.parent()?;
    let audio = |name: &str| [".ogg", ".mp3", ".wav", ".flac"].iter().any(|x| name.ends_with(x));
    let files: Vec<(PathBuf, String)> = std::fs::read_dir(dir).ok()?.flatten().map(|f| (f.path(), f.file_name().to_string_lossy().to_lowercase())).collect();
    // named in any case, the songs come from windows; Etterna plays the folder's song when none is named
    let named = field("AudioFilename:").map(|n| n.to_lowercase());
    let music = files.iter().find(|(_, n)| Some(n) == named.as_ref()).or_else(|| files.iter().find(|(_, n)| audio(n))).map(|(p, _)| p.clone());
    let meter = e.pointer("/chart/meter").and_then(Value::as_i64).unwrap_or(1);
    Some(EttChart { md5: crate::replays::md5_hex(osu.as_bytes()), creator: field("Creator:"), version: field("Version:"), music, key, osu, meter, clock, path: path.clone(), keys: e.pointer("/chart/keys").and_then(Value::as_u64).unwrap_or(0) as usize, difficulty: etterna_difficulty(e).unwrap_or("Edit") })
}

// the notes the reader saw judged since its last line: { reset, judged: [[row, column, offset ms or null]], scale }
pub fn on_etterna_events(b: &Arc<Bridge>, ev: &Value) {
    let reset = ev.get("reset").and_then(Value::as_bool) == Some(true);
    let root = if reset { crate::etterna::locate() } else { None };
    let scale = ev.get("scale").and_then(Value::as_f64).filter(|s| *s > 0.0).or_else(|| crate::etterna::score::judge_scale(root.as_ref()?));
    let mut s = b.st();
    let settings = s.config.settings.clone();
    let t = &mut s.reader;
    let keys = t.etterna.as_ref().and_then(|e| e.pointer("/chart/keys")).and_then(Value::as_u64).unwrap_or(0) as usize;
    if !(1..=18).contains(&keys) {
        return;
    }
    if reset || t.ett_lanes.as_ref().is_none_or(|l| l.columns.len() != keys) {
        t.ett_lanes = Some(EttLanes { scale: 1.0, columns: vec![EttLane::default(); keys] });
    }
    let rate = t.etterna.as_ref().map_or(1.0, etterna_rate);
    if reset {
        t.ett_behind_ms = root.as_ref().and_then(|r| crate::etterna::score::global_offset(r)).unwrap_or(0.0) * rate * 1000.0;
        t.ett_behind_read = false;
    }
    if !t.ett_behind_read {
        let key = t.etterna.as_ref().and_then(|e| e.pointer("/chart/key")).and_then(Value::as_str);
        let clock = t.ett_chart.as_ref().filter(|c| Some(c.key.as_str()) == key).and_then(|c| c.clock.as_ref());
        if let Some(ms) = clock.and_then(|c| behind_ms(ev, rate, |row| c.ms(row))) {
            t.ett_behind_ms = ms;
            t.ett_behind_read = true;
        }
    }
    let lanes = t.ett_lanes.as_mut().expect("set above");
    if let Some(scale) = scale {
        lanes.scale = scale;
    }
    for j in ev.get("judged").and_then(Value::as_array).into_iter().flatten() {
        let Some(c) = j.get(1).and_then(Value::as_u64).and_then(|c| lanes.columns.get_mut(c as usize)) else { continue };
        let offset = j.get(2).and_then(Value::as_f64);
        c.points += offset.map_or(crate::etterna::score::WIFE3_MISS, |ms| crate::etterna::score::wife3(ms, lanes.scale));
        c.counts[ett_judgement(offset, lanes.scale)] += 1;
        c.taps += 1;
    }
    let live = ett_lanes_shown(lanes, settings.as_ref());
    let columns: Vec<[u32; 6]> = lanes.columns.iter().map(|c| c.counts).collect();
    t.live_unsent |= t.ett_live != live;
    t.ett_live = live;
    if t.live_unsent && (reset || now_ms() - t.live_sent_at >= LIVE_EVERY_MS) {
        t.live_sent_at = now_ms();
        t.live_unsent = false;
        b.broadcast_live(true, &t.ett_live);
    }
    let judge = scale.and_then(crate::etterna::score::judge_of);
    crate::live::on_etterna_events(&mut s, ev, columns, judge);
    if reset {
        s.reader.ett_played = None;
    }
    if let (Some(notes), Some(chart)) = (ev.get("notes").cloned(), s.reader.ett_chart.clone()) {
        let b2 = b.clone();
        b.spawn(async move {
            let Ok(Some(p)) = tokio::task::spawn_blocking(move || played(&chart, &notes)).await else { return };
            let mut s = b2.st();
            if s.reader.ett_chart.as_ref().is_some_and(|c| c.key == p.key) {
                s.reader.ett_played = Some(Arc::new(p));
            }
        });
    }
}

// from the first press near a note, which Etterna keeps with how far off it was
fn behind_ms(ev: &Value, rate: f64, note_ms: impl Fn(i64) -> f64) -> Option<f64> {
    ev.get("inputs")?.as_array()?.iter().find_map(|i| {
        let row = i.get(3)?.as_i64().filter(|r| *r >= 0)?;
        Some(note_ms(row) + i.get(4)?.as_f64()? * rate * 1000.0 - i.get(2)?.as_f64()? * 1000.0)
    })
}

// the same shape as live_accuracy's, the accuracy as wife%
fn ett_lanes_shown(lanes: &EttLanes, settings: Option<&crate::types::Settings>) -> Option<Value> {
    let keys = lanes.columns.len();
    let thumb_left = !settings.is_some_and(|s| s.thumb_right);
    let own = settings.and_then(|s| s.fingers.get(&keys.to_string())).map(Vec::as_slice);
    let fingers = crate::analysis::column_fingers(keys, thumb_left, own);
    let wife = |points: f64, taps: u32| (taps > 0).then(|| (points / (2.0 * taps as f64) * 10_000.0).round() / 100.0);
    let mut hands = [(0.0, 0u32); 2];
    let columns: Vec<Value> = lanes
        .columns
        .iter()
        .zip(&fingers)
        .map(|(c, (hand, finger))| {
            let h = &mut hands[usize::from(*hand == "right")];
            h.0 += c.points;
            h.1 += c.taps;
            json!({ "hand": hand, "finger": finger, "acc": wife(c.points, c.taps), "misses": c.counts[5] })
        })
        .collect();
    let judged = hands[0].1 + hands[1].1;
    (judged > 0).then(|| json!({ "columns": columns, "hands": { "left": wife(hands[0].0, hands[0].1), "right": wife(hands[1].0, hands[1].1) }, "judged": judged, "wife": true }))
}

pub(crate) fn etterna_difficulty(e: &Value) -> Option<&'static str> {
    let d = e.pointer("/chart/difficulty")?.as_u64()?;
    ["Beginner", "Easy", "Medium", "Hard", "Challenge", "Edit"].get(d as usize).copied()
}

// the rate picked at song select, and the one being played once a song starts. Etterna keeps it as
// a float, 1.1 coming out as 1.100000023841858
pub(crate) fn etterna_rate(e: &Value) -> f64 {
    let play = e.get("screen").and_then(Value::as_str).is_some_and(|s| s.contains("Gameplay") || s == "ScreenStageInformation");
    let r = e.get(if play { "play_rate" } else { "rate" }).and_then(Value::as_f64).filter(|r| *r > 0.0).unwrap_or(1.0);
    (r * 100.0).round() / 100.0
}

// the account a play finishing now is sent to
pub(crate) fn binding(s: &crate::State) -> Option<Binding> {
    let status = s.connection.status.as_str();
    s.config.connection.as_ref().filter(|c| c.refresh_token.is_some() && ["connected", "offline", "not_in_beta"].contains(&status)).map(|c| Binding {
        issuer: c.issuer.clone(),
        environment: c.environment.clone(),
        user_id: c.user_id.clone(),
        installation_id: c.installation_id.clone(),
    })
}

// the reader's Etterna part, on every line it sends
pub fn on_etterna(b: &Arc<Bridge>, e: Option<&Value>) {
    let e = e.filter(|v| v.is_object()).cloned();
    if let Some(exe) = e.as_ref().and_then(|e| e.get("exe")).and_then(Value::as_str) {
        crate::etterna::seen_exe(exe);
    }
    if let Some(version) = e.as_ref().and_then(|e| e.get("version").or_else(|| e.get("release"))).and_then(Value::as_str) {
        crate::etterna::seen_version(version);
    }
    let screen = e.as_ref().and_then(|e| e.get("screen")).and_then(Value::as_str).unwrap_or("");
    let (changed, finished, closed) = {
        let mut s = b.st();
        let t = &mut s.reader;
        // a song played, not a replay watched or practice: those screens are named apart
        let mut finished = None;
        if ["ScreenGameplay", "ScreenNetGameplay"].contains(&screen) {
            t.etterna_since.get_or_insert(now_ms());
        } else if screen.contains("Evaluation") {
            finished = t.etterna_since.take().zip(e.clone());
        } else if !screen.is_empty() && screen != "ScreenStageInformation" {
            t.etterna_since = None;
        }
        let was_open = t.etterna.is_some();
        let before = t.etterna.as_ref().map(etterna_public);
        let said = e.as_ref().map(etterna_log);
        if said != t.ett_logged {
            match &said {
                Some(line) => log!("{line}"),
                None if t.ett_logged.is_some() => log!("etterna: closed"),
                None => {}
            }
            t.ett_logged = said;
        }
        let playing = ["ScreenGameplay", "ScreenNetGameplay"].contains(&screen);
        t.etterna = e;
        t.ett_read_at = now_ms();
        let music = t.etterna.as_ref().and_then(|e| e.get("music_seconds")).and_then(Value::as_f64).filter(|_| playing);
        let ms = music.map(|s| (s * 1000.0 + t.ett_behind_ms).round() as i64);
        // Etterna has no pause to read: a song whose time didn't move since the last read
        let still = ms.is_some() && ms == t.ett_music_ms;
        t.ett_music_ms = ms;
        let rate = t.etterna.as_ref().map_or(1.0, etterna_rate);
        send_clock(b, t, true, ms.map(|ms| Clock { time: ms as f64, read_at: now_ms(), paused: still, rate }));
        let key = t.etterna.as_ref().and_then(|e| e.pointer("/chart/key")).and_then(Value::as_str).map(String::from);
        if key != t.ett_chart_for {
            t.ett_chart_for = key.clone();
            t.ett_chart = None;
            if let (Some(key), Some(e)) = (key, t.etterna.clone()) {
                let b2 = b.clone();
                b.spawn(async move {
                    let Ok(Some(chart)) = tokio::task::spawn_blocking(move || convert_selected(&e)).await else { return };
                    let mut s = b2.st();
                    if s.reader.ett_chart_for.as_deref() == Some(key.as_str()) {
                        s.reader.ett_chart = Some(Arc::new(chart));
                    }
                });
            }
        }
        let restart = crate::etterna::app::restart_pending();
        let restart_changed = std::mem::replace(&mut t.ett_restart_shown, restart) != restart;
        (t.etterna.as_ref().map(etterna_public) != before || restart_changed, finished, was_open && t.etterna.is_none())
    };
    // as Etterna closes, not at the next tick: one opened again within seconds would miss it
    if closed {
        let b2 = b.clone();
        b.spawn(async move {
            let _ = tokio::task::spawn_blocking(move || crate::etterna::app::tick(&b2)).await;
        });
    }
    if changed {
        b.broadcast();
    }
    if let Some((since, eval)) = finished {
        let b2 = b.clone();
        // the input file can be a moment older than the first line read in the song
        b.spawn(async move { crate::etterna::score::finished(&b2, eval, since - 60_000).await });
    }
}

// a path as osu! sees it. stable runs under wine on linux, where only Z: is the real filesystem
fn local_path(p: &str) -> Option<PathBuf> {
    if p.is_empty() {
        return None;
    }
    if cfg!(windows) || p.starts_with('/') {
        return Some(PathBuf::from(p));
    }
    wine_path(p, &wine_prefixes())
}

// osu!.cfg's BeatmapDirectory can be relative to the game folder, and the reader passes that on as is
fn songs_path(game: &Path, p: &str) -> Option<PathBuf> {
    if p.is_empty() {
        return None;
    }
    if p.contains(':') || p.starts_with(['\\', '/']) {
        return local_path(p);
    }
    Some(game.join(p.replace('\\', "/")))
}

// X:\a\b through the prefix's dosdevices/x: link. osu-winello puts osu! on D:
fn wine_path(p: &str, prefixes: &[PathBuf]) -> Option<PathBuf> {
    let (drive, rest) = p.split_once(":\\")?;
    let drive = drive.to_ascii_lowercase();
    if drive.len() != 1 || !drive.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    let rest = rest.replace('\\', "/");
    if drive == "z" {
        return Some(PathBuf::from(format!("/{rest}")));
    }
    prefixes.iter().map(|w| w.join("dosdevices").join(format!("{drive}:")).join(&rest)).find(|f| f.exists())
}

// osu! runs in a prefix that isn't ours to ask about
fn wine_prefixes() -> Vec<PathBuf> {
    let home = crate::home();
    let data = crate::var("XDG_DATA_HOME").map(PathBuf::from).unwrap_or(home.join(".local").join("share"));
    let mut all: Vec<PathBuf> = crate::var("WINEPREFIX").map(PathBuf::from).into_iter().collect();
    all.push(data.join("wineprefixes").join("osu-wineprefix"));
    if let Ok(dirs) = std::fs::read_dir(data.join("wineprefixes")) {
        all.extend(dirs.flatten().map(|d| d.path()));
    }
    all.push(home.join(".wine"));
    all
}

pub(crate) fn mods_number(mods: &Value) -> i64 {
    mods.get("number").and_then(Value::as_i64).unwrap_or(0)
}

pub(crate) fn mods_name(mods: &Value) -> String {
    mods.get("name").and_then(Value::as_str).unwrap_or("").to_string()
}

// how many of a lazer play's judgements are in, and how many there will be
fn lazer_judgements(raw: &Value, mods: &Value) -> Option<(u64, u64)> {
    let mods = mods_name(mods);
    let has = |m: &[u8]| mods.as_bytes().chunks(2).any(|x| x == m);
    // these two change how many
    let of = if has(b"IN") {
        "invert"
    } else if has(b"HO") {
        "holdOff"
    } else {
        "all"
    };
    let all = raw.pointer(&format!("/beatmap/stats/judgements/{of}")).and_then(Value::as_u64).filter(|n| *n > 0)?;
    let columns = raw.pointer("/play/columns").and_then(Value::as_array);
    Some((columns.into_iter().flatten().filter_map(Value::as_array).flatten().filter_map(Value::as_u64).sum(), all))
}

fn is_mania(mode: &Value) -> bool {
    mode.get("number").and_then(Value::as_i64) == Some(3)
        || mode.get("name").and_then(Value::as_str).is_some_and(|n| n.to_lowercase().contains("mania"))
}

fn result_key(rs: &Value) -> String {
    rs.get("hits").unwrap_or(&Value::Null).to_string()
}

fn populated(rs: &Value) -> bool {
    rs.get("hits").and_then(Value::as_object).is_some_and(|h| h.values().any(|n| n.as_u64().is_some_and(|n| n > 0)))
}

fn str_of(v: Option<&Value>) -> Option<String> {
    v.and_then(Value::as_str).map(String::from)
}

fn selected_map(raw: &Value) -> Option<Value> {
    let bm = raw.get("beatmap")?;
    if bm.pointer("/mode/number").and_then(Value::as_i64) != Some(3) {
        return None;
    }
    let md5 = bm.get("checksum").and_then(Value::as_str).filter(|c| crate::leaderboard::valid_md5(c))?.to_lowercase();
    let keys = bm.pointer("/stats/cs/original").and_then(Value::as_f64).map(f64::round);
    // the play's once it's started, before that the ones picked in song select, as only the play
    // has its own
    let raw_mods = raw.pointer("/play/mods").filter(|m| !m.is_null()).or_else(|| raw.pointer("/menu/mods")).unwrap_or(&Value::Null);
    let acronyms = crate::presence::mod_acronyms(raw_mods);
    let (speed, mods) = crate::leaderboard::variant(&acronyms);
    let has = |m: &str| acronyms.iter().any(|a| a == m);
    Some(json!({
        "md5": md5,
        // osu!'s id for it, none for a map that was never submitted or one made here
        "id": bm.get("id").and_then(Value::as_i64).filter(|id| *id > 0),
        "artist": bm.get("artist"),
        "title": bm.get("title"),
        "version": bm.get("version"),
        "keys": keys,
        "speed": speed,
        "mods": mods,
        // for its dan, which goes by the exact rate and the judging
        "rate": crate::presence::mod_rate(raw_mods, &acronyms),
        "od": if has("HR") { Some("HR") } else if has("EZ") { Some("EZ") } else { None },
    }))
}

fn map_cover(raw: &Value, client: &str) -> Option<Cover> {
    let file = str_of(raw.pointer("/files/background")).filter(|x| !x.is_empty())?;
    if client == "lazer" {
        return Some(Cover { lazer: Some(true), folder: None, file });
    }
    let folder = str_of(raw.pointer("/folders/beatmap")).filter(|x| !x.is_empty())?;
    Some(Cover { lazer: None, folder: Some(folder), file })
}

const LIVE_EVERY_MS: i64 = 250;

struct Clock {
    // in the map's own ms, which go by at the rate
    time: f64,
    read_at: i64,
    paused: bool,
    rate: f64,
}

// where the song is in a play, for the overlay's map density: a few times a second, at once when it
// starts, pauses, resumes or ends
fn send_clock(b: &Bridge, t: &mut ReaderState, etterna: bool, clock: Option<Clock>) {
    let i = usize::from(etterna);
    // a play's first reading counts as still: whether the song moves only shows on the second, and
    // stable's sits at its start while the map fades in
    let clock = clock.map(|c| Clock { paused: c.paused || t.clock_paused[i].is_none(), ..c });
    let paused = clock.as_ref().map(|c| c.paused);
    if paused == t.clock_paused[i] && (clock.is_none() || now_ms() - t.clock_sent_at[i] < LIVE_EVERY_MS) {
        return;
    }
    t.clock_paused[i] = paused;
    t.clock_sent_at[i] = now_ms();
    let clock = clock.map(|c| json!({ "time": c.time.round(), "readAt": c.read_at, "paused": c.paused, "rate": c.rate }));
    b.broadcast_clock(etterna, &clock);
}
// ScoreV2's bit in osu!'s mods
const SCORE_V2: u64 = 1 << 29;

// from the reader's judgements so far by column: [perfect, great, good, ok, meh, miss]
fn live_accuracy(raw: &Value, settings: Option<&crate::types::Settings>) -> Option<Value> {
    if raw.pointer("/state/name").and_then(Value::as_str) != Some("play") {
        return None;
    }
    let columns: Vec<[u32; 6]> = serde_json::from_value(raw.pointer("/play/columns")?.clone()).ok()?;
    let keys = columns.len();
    if !(1..=18).contains(&keys) {
        return None;
    }
    let mode = if raw.get("client").and_then(Value::as_str) == Some("lazer") {
        crate::judge::Mode::Lazer
    } else if raw.pointer("/play/mods/number").and_then(Value::as_u64).is_some_and(|m| m & SCORE_V2 != 0) {
        crate::judge::Mode::StableV2
    } else {
        crate::judge::Mode::Stable
    };
    let thumb_left = !settings.is_some_and(|s| s.thumb_right);
    let own = settings.and_then(|s| s.fingers.get(&keys.to_string())).map(Vec::as_slice);
    let fingers = crate::analysis::column_fingers(keys, thumb_left, own);
    let acc = |units: &[u32; 7]| (units[1..].iter().sum::<u32>() > 0).then(|| (crate::judge::accuracy(units, mode) * 100.0).round() / 100.0);
    let units = |c: &[u32; 6]| {
        let mut u = [0; 7];
        u[1..].copy_from_slice(c);
        u
    };
    let mut hands = [[0u32; 7]; 2];
    let columns: Vec<Value> = columns
        .iter()
        .zip(&fingers)
        .map(|(c, (hand, finger))| {
            let u = units(c);
            let side = &mut hands[usize::from(*hand == "right")];
            for (sum, n) in side.iter_mut().zip(u) {
                *sum += n;
            }
            json!({ "hand": hand, "finger": finger, "acc": acc(&u), "misses": c[5] })
        })
        .collect();
    let judged: u32 = hands.iter().map(|h| h[1..].iter().sum::<u32>()).sum();
    Some(json!({ "columns": columns, "hands": { "left": acc(&hands[0]), "right": acc(&hands[1]) }, "judged": judged }))
}

// the reader goes by stable's .cfg, which has whatever was last typed into the login box. a score
// in the connected account's name is the player's own all the same
fn own_play(raw: &mut Value, account: Option<String>) {
    let Some(name) = str_of(raw.get("replayPlayer")) else { return };
    let plain = |n: &str| n.trim().replace('_', " ").to_lowercase();
    if account.is_some_and(|a| plain(&a) == plain(&name)) {
        for part in ["play", "resultsScreen"] {
            if let Some(o) = raw.get_mut(part).and_then(Value::as_object_mut) {
                o.remove("replay");
            }
        }
    }
}

pub(crate) fn on_frame(b: &Arc<Bridge>, mut raw: Value) {
    let game = json!({ "client": raw.get("client"), "game": raw.get("game") });
    let mut finished = None;
    {
        let mut s = b.st();
        own_play(&mut raw, s.config.connection.as_ref().and_then(|c| str_of(Some(&c.username))));
        let live = live_accuracy(&raw, s.config.settings.as_ref());
        let picked_songs = s.config.settings.as_ref().and_then(|x| x.songs_dir.as_deref()).map(PathBuf::from);
        let t = &mut s.reader;
        t.last_frame_at = now_ms();
        if !t.osu {
            t.osu = true;
            t.blocked = None;
            b.broadcast();
        }
        let state = str_of(raw.pointer("/state/name"))
            .or_else(|| raw.pointer("/state/number").map(|n| n.to_string()))
            .unwrap_or_else(|| "unknown".into());
        let player = str_of(raw.pointer("/profile/name"));
        let client = if raw.get("client").and_then(Value::as_str) == Some("lazer") { "lazer" } else { "stable" };
        // lazer reports "." here, its skins have no folder
        if client == "stable" {
            t.skin = str_of(raw.pointer("/folders/skin")).filter(|x| !x.is_empty());
        }
        if client == "lazer" {
            if let Some(songs) = raw.pointer("/folders/songs").and_then(Value::as_str).filter(|x| !x.is_empty()) {
                t.lazer_files_dir = PathBuf::from(songs);
            }
        } else {
            let folder = |k: &str| raw.pointer(&format!("/folders/{k}")).and_then(Value::as_str).unwrap_or_default().to_string();
            let folders = (folder("game"), folder("songs"));
            if t.stable_folders.as_ref() != Some(&folders) {
                let game = local_path(&folders.0);
                let songs = picked_songs.or_else(|| game.as_deref().and_then(|g| songs_path(g, &folders.1)));
                if let (Some(game), Some(songs)) = (game, songs) {
                    if t.stable_dirs.as_ref() != Some(&(game.clone(), songs.clone())) && game.is_dir() {
                        let missing = if songs.is_dir() { "" } else { " (not found)" };
                        log!("osu! is in {}, its songs in {}{missing}", game.display(), songs.display());
                        t.stable_dirs = Some((game, songs));
                    }
                }
                t.stable_folders = Some(folders);
            }
        }
        if t.state.as_deref() != Some(&state) || t.player != player || t.client.as_deref() != Some(client) {
            t.state = Some(state.clone());
            t.player = player;
            t.client = Some(client.into());
            b.broadcast();
        }

        // the play's hands stay up on its own results, as they were at its end
        let ended = state == "resultScreen"
            && match t.prev_state.as_deref() {
                Some("play") => t.last_play.as_ref().is_some_and(|p| p.whose == "playing"),
                Some("resultScreen") => t.own_results,
                _ => false,
            };
        let live = if ended { t.last_play.as_ref().and_then(|p| p.live.clone()) } else { live };
        // a few times a second is enough to watch, each one redraws the page
        if t.live != live {
            let edge = live.is_none() || t.live.is_none();
            t.live = live.clone();
            t.live_unsent = true;
            if edge {
                t.live_sent_at = 0;
            }
        }
        if t.live_unsent && now_ms() - t.live_sent_at >= LIVE_EVERY_MS {
            t.live_sent_at = now_ms();
            t.live_unsent = false;
            b.broadcast_live(false, &t.live);
        }

        let map = selected_map(&raw);
        if t.map != map {
            t.map = map;
            b.broadcast();
        }
        t.map_cover = t.map.as_ref().and_then(|_| map_cover(&raw, client));

        if t.prev_state.as_deref() == Some("resultScreen") && state != "resultScreen" {
            t.results_left_at = now_ms();
        }
        if state == "play" {
            if let Some(n) = raw.pointer("/play/retries").and_then(Value::as_i64) {
                t.play_retries = Some(n);
            }
            if t.prev_state.as_deref() != Some("play") {
                // retry or watch replay from results, remember which score was up. lazer goes back
                // to song select for a moment on the way
                let from_results = t.prev_state.as_deref() == Some("resultScreen") || now_ms() - t.results_left_at < FROM_RESULTS_MS;
                t.viewed_result = if from_results { t.last_result_shown.clone() } else { None };
                t.replay = from_results && !t.own_results;
                t.play_started_at = now_ms();
                t.torii = client == "lazer" && t.lazer_files_dir.parent().is_some_and(crate::lazer::is_torii);
                t.saw_start = false;
                t.saw_unjudged = false;
                t.furthest = 0.0;
            }
            let null = Value::Null;
            let bm = raw.get("beatmap").unwrap_or(&null);
            let g = |v: &Value, k: &str| v.get(k).cloned().unwrap_or(Value::Null);
            let files = raw.get("files").unwrap_or(&null);
            let at = |k: &str| bm.pointer(&format!("/time/{k}")).and_then(Value::as_f64).unwrap_or(0.0);
            // a read of lazer can miss the map or the song's time for a moment
            let blind = client == "lazer" && ["live", "lastObject"].iter().any(|k| bm.pointer(&format!("/time/{k}")).and_then(Value::as_f64).is_none());
            let at_start = !blind && at("live") <= at("firstObject");
            t.saw_start |= at_start;
            if t.saw_start {
                t.furthest = t.furthest.max(at("live"));
            }
            let before = t.last_play.as_ref().filter(|p| p.started_at == t.play_started_at).cloned();
            let mods = raw.pointer("/play/mods").filter(|m| !m.is_null()).or(before.as_ref().map(|p| &p.mods)).cloned().unwrap_or(Value::Null);
            // lazer's time is the song's, which stops with its audio even if there are notes after it
            let judgements = lazer_judgements(&raw, &mods).filter(|_| client == "lazer");
            t.saw_unjudged |= judgements.is_some_and(|(judged, all)| judged < all);
            let judged = t.saw_unjudged && judgements.is_some_and(|(judged, all)| judged >= all);
            // where the reader said it was, lazer's by hash under files/
            let map_file = |k: &str| match (str_of(files.get(k)).filter(|x| !x.is_empty()), client == "lazer") {
                (Some(f), true) => Some(t.lazer_files_dir.join(f).to_string_lossy().into_owned()),
                (Some(f), false) => match (str_of(raw.pointer("/folders/beatmap")).filter(|x| !x.is_empty()), &t.stable_dirs) {
                    (Some(folder), Some((_, songs))) => Some(songs.join(folder.replace('\\', "/")).join(f).to_string_lossy().into_owned()),
                    _ => None,
                },
                _ => None,
            };
            let play = LastPlay {
                client: client.into(),
                // stable says the mode being played, a convert's map says osu!
                mode: raw.pointer("/play/mode").filter(|m| !m.is_null()).cloned().unwrap_or_else(|| g(bm, "mode")),
                // a play's mods can't change. stable's last frames can read its score as it's
                // taken down, so they're the first ones read; lazer's settings can come a moment later
                mods: t
                    .last_play
                    .as_ref()
                    .filter(|p| client == "stable" && p.started_at == t.play_started_at && !p.mods.is_null())
                    .map(|p| p.mods.clone())
                    .unwrap_or_else(|| raw.pointer("/play/mods").cloned().unwrap_or(Value::Null)),
                whose: if t.replay || raw.pointer("/play/replay").and_then(Value::as_bool) == Some(true) { "watching_replay" } else { "playing" },
                beatmap: Beatmap {
                    md5: str_of(bm.get("checksum")).map(|c| c.to_lowercase()),
                    artist: g(bm, "artist"),
                    title: g(bm, "title"),
                    version: g(bm, "version"),
                    set: g(bm, "set"),
                    keys: bm
                        .pointer("/stats/cs/converted")
                        .filter(|v| !v.is_null())
                        .or(bm.pointer("/stats/cs/original"))
                        .cloned()
                        .unwrap_or(Value::Null),
                },
                chart_file: map_file("beatmap"),
                audio_file: map_file("audio"),
                cover: map_cover(&raw, client),
                completed: judged || at("lastObject") > 0.0 && at("live") >= at("lastObject") && (t.saw_start || client != "lazer"),
                through: t.saw_start && at("lastObject") > 0.0 && t.furthest >= at("lastObject") / 2.0,
                read: (at("live"), at("lastObject"), judgements),
                started_at: t.play_started_at,
                // the most judged so far: a play's end can reset the reader's counts on its last frames
                live: {
                    let judged = |l: &Option<Value>| l.as_ref().and_then(|l| l["judged"].as_u64()).unwrap_or(0);
                    let before = before.as_ref().and_then(|p| p.live.clone());
                    if judged(&live) >= judged(&before) { live.clone() } else { before }
                },
            };
            let play = match before.filter(|_| blind) {
                Some(b) => LastPlay { completed: b.completed || play.completed, live: play.live, ..b },
                None => play,
            };
            // a finished torii play is kept as it ended: torii's results are over the player, so play
            // again or going back to song select can come while it still says play
            let finished = t.last_play.as_ref().filter(|p| t.torii && p.completed && p.started_at == t.play_started_at).cloned();
            match finished {
                Some(done) if at("live") < at("lastObject") - RESTART_GAP_MS => {
                    t.pending_finish = Some(PendingFinish { since: now_ms(), play: done, viewed: None, stale: None, retried: false });
                    t.play_started_at = now_ms();
                    t.saw_start = at_start;
                    t.saw_unjudged = false;
                    t.furthest = at("live");
                    t.last_play = Some(LastPlay { started_at: t.play_started_at, completed: false, through: false, ..play });
                }
                Some(_) => {}
                None => t.last_play = Some(play),
            }
        }

        // a play still loading is a play to the reader, the song still where its preview is: all of
        // lazer's loading screen, stable's for as long as the map takes. no clock until the play's own
        // time was seen at its start
        let started = state == "play" && t.saw_start;
        let clock = raw.pointer("/beatmap/time/live").and_then(Value::as_f64).filter(|_| started).map(|time| Clock {
            time,
            read_at: raw.pointer("/beatmap/time/readAt").and_then(Value::as_i64).unwrap_or(t.last_frame_at),
            paused: raw.pointer("/game/pauseMenu").and_then(Value::as_bool) == Some(true) || raw.pointer("/game/paused").and_then(Value::as_bool) == Some(true),
            rate: t.map.as_ref().and_then(|m| m["rate"].as_f64()).unwrap_or(1.0),
        });
        send_clock(b, t, false, clock);

        // multiplayer results aren't resultScreen: stable has its own ranking screens, and to the
        // reader lazer goes straight back to the room (or the playlist). a lazer play left for song
        // select or the menu was quit before its results, lazer kept no score or replay of it
        let room_results = if client == "lazer" {
            !["play", "resultScreen", "selectPlay", "menu"].contains(&state.as_str())
        } else {
            ["rankingVs", "rankingTeam", "rankingTagCoop"].contains(&state.as_str())
        };
        if room_results && t.prev_state.as_deref() == Some("play") {
            if let Some(play) = t.last_play.clone().filter(|p| p.completed) {
                t.pending_finish = Some(PendingFinish { since: now_ms(), play, viewed: None, stale: None, retried: false });
            }
        }

        if state == "resultScreen" && t.prev_state.as_deref() != Some("resultScreen") {
            let finished = t.prev_state.as_deref() == Some("play");
            t.own_results = finished && t.last_play.as_ref().is_some_and(|p| p.whose == "playing");
            if let Some(play) = t.last_play.as_ref().filter(|p| finished && p.client == "lazer" && p.whose == "playing" && !p.completed && !p.through) {
                let (live, last, judgements) = play.read;
                let judged = judgements.map_or("judgements unknown".into(), |(judged, all)| format!("{judged} of {all} judged"));
                let seen = if t.saw_start { "" } else { "not " };
                log!("not counted as finished: {} (at {live} of {last} ms, {judged}, start {seen}seen)", crate::types::text(&play.beatmap.title));
            }
            // lazer shows results of finished plays only, whatever its mods did to the last notes
            if let Some(play) = t.last_play.clone().filter(|p| finished && (p.completed || p.through || p.client != "lazer")) {
                let retried = t.play_retries.zip(t.results_retries).is_some_and(|(now, then)| now > then);
                t.pending_finish = Some(PendingFinish { since: now_ms(), play, viewed: t.viewed_result.clone(), stale: t.last_result_shown.clone(), retried });
            }
            t.results_retries = t.play_retries;
        }

        if let Some(pending) = &t.pending_finish {
            // resultsScreen lags a few polls behind the state change
            let rs = raw.get("resultsScreen").cloned().unwrap_or(json!({}));
            let fresh = state == "resultScreen" && populated(&rs) && Some(result_key(&rs)) != pending.stale;
            if state != "resultScreen" || fresh || now_ms() - pending.since > 5000 {
                let finish = t.pending_finish.take().unwrap();
                finished = Some((finish, fresh.then_some(rs)));
            }
        }

        if state == "resultScreen" {
            if let Some(rs) = raw.get("resultsScreen").filter(|rs| populated(rs)) {
                t.last_result_shown = Some(result_key(rs));
            }
        }

        t.prev_state = Some(state);
        t.last_frame = Some(raw);
    }
    crate::live::on_game(b, &game);
    if let Some((finish, rs)) = finished {
        on_play_finished(b, finish, rs);
    }
}

fn on_play_finished(b: &Arc<Bridge>, finish: PendingFinish, rs: Option<Value>) {
    let PendingFinish { play, viewed, stale, retried, .. } = finish;
    let bm = &play.beatmap;
    let label = format!("{} - {} [{}]", crate::types::text(&bm.artist), crate::types::text(&bm.title), crate::types::text(&bm.version));
    // the reader tells a replay by its results: lazer's ReplayPlayer, stable's name that isn't this computer's
    if rs.as_ref().and_then(|r| r.get("replay")).and_then(Value::as_bool) == Some(true) {
        return log!("skip (watched replay): {label}");
    }
    if play.whose != "playing" {
        return log!("skip ({}): {label}", play.whose.replace('_', " "));
    }
    // same results as before = watched the replay, unless stable counted a retry
    if rs.is_none() && viewed.is_some() && viewed == stale && !retried {
        return log!("skip (watched replay): {label}");
    }
    let rs = rs.unwrap_or(json!({}));
    let g = |k: &str| rs.get(k).cloned().unwrap_or(Value::Null);
    // the .osr header decides for real before anything is sent
    if !is_mania(&play.mode) {
        return log!("skip (not mania): {label}");
    }
    let mods = rs.get("mods").filter(|m| !m.is_null()).cloned().unwrap_or(play.mods.clone());
    if mods_number(&mods) & AUTOMATED_MODS != 0 {
        return log!("skip (automated mods {}): {label}", mods_name(&mods));
    }
    let Some(md5) = bm.md5.clone() else {
        return log!("skip (no beatmap checksum): {label}");
    };
    let practice = crate::practice::is_practice(b, &md5, &crate::types::text(&bm.version));

    let item = {
        let mut s = b.st();
        let kept = s.sends_no_plays() && !practice;
        let binding = binding(&s);
        let item = Item {
            id: format!("cbt-{}", uuid::Uuid::new_v4()),
            session_id: b.session_id.clone(),
            captured_at: iso_now(),
            detected_at_ms: now_ms(),
            binding,
            play: Play {
                client: Some(play.client.clone()),
                beatmap_md5: md5,
                artist: bm.artist.clone(),
                title: bm.title.clone(),
                version: bm.version.clone(),
                set: bm.set.clone(),
                keys: bm.keys.clone(),
                cover: play.cover.clone(),
                chart_file: play.chart_file.clone(),
                audio_file: play.audio_file.clone(),
                mods: mods_name(&mods),
                rate: None,
                player_name: Value::Null,
                score: Value::Null,
                accuracy: g("accuracy"),
                result_created_at: Value::Null,
                etterna: None,
            },
            phase: "waiting_replay".into(),
            local: false,
            replay: None,
            chart: None,
            submission_id: None,
            receipt: None,
            chart_sent: false,
            error: None,
            attempts: 0,
            next_attempt_at: 0,
            chart_needed: None,
            poll_delay: None,
            held_from: None,
            on_hold: false,
            practice,
            kept,
            live: play.live.clone(),
        };
        s.queue.items.push(item.clone());
        item
    };
    b.save_queue_later();
    log!("finished: {label} {}; waiting for the replay file", if item.play.mods.is_empty() { "NM" } else { &item.play.mods });
    b.broadcast();
    let b2 = b.clone();
    b.spawn(async move { replays::match_replays(&b2).await });
}

// hashi-reader closed: nothing's read until it's back
pub(crate) fn reader_gone(b: &Arc<Bridge>) {
    {
        let mut s = b.st();
        let t = &mut s.reader;
        t.connected = false;
        t.gone();
        // a blocked reader is started again now and then to pick up the fix, Etterna's still there
        if t.blocked.is_none() {
            t.etterna = None;
        }
        // a new reader hasn't said anything about Etterna yet
        t.ett_read_at = 0;
        t.prev_state = None;
        t.last_play = None;
        t.pending_finish = None;
    }
    b.broadcast();
}

// the reader found no osu! to read
pub(crate) fn osu_gone(b: &Arc<Bridge>) {
    let was = {
        let mut s = b.st();
        let was = s.reader.osu;
        s.reader.gone();
        was
    };
    if was {
        b.broadcast();
    }
}

// the system keeps it out of osu!. `fix`: the command that lets it in on linux, windows has none
#[derive(PartialEq)]
pub struct Blocked {
    pub fix: Option<String>,
}

pub(crate) fn set_blocked(b: &Arc<Bridge>, blocked: Option<Blocked>) {
    let changed = {
        let mut s = b.st();
        let changed = s.reader.blocked != blocked;
        if changed {
            if let Some(Blocked { fix: Some(fix) }) = &blocked {
                log!("a game is running but can't be read; fix: {fix}");
            }
            s.reader.blocked = blocked;
        }
        changed
    };
    if changed {
        b.broadcast();
    }
}

// the reader says something at least once a second, a quiet one is stuck
pub(crate) fn watch_osu_frames(b: &Arc<Bridge>) {
    let b2 = b.clone();
    b.spawn(async move {
        let mut second = tokio::time::interval(Duration::from_secs(1));
        loop {
            second.tick().await;
            let stopped = {
                let mut s = b2.st();
                let quiet = now_ms() - s.reader.last_frame_at;
                let stopped = s.reader.osu && quiet > 3000;
                if stopped {
                    log!("nothing from the reader for {:.1}s in {}", quiet as f64 / 1000.0, s.reader.state.as_deref().unwrap_or("?"));
                    s.reader.gone();
                }
                stopped
            };
            if stopped {
                b2.broadcast();
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    #[test]
    fn live_accuracy_by_column_and_hand() {
        let raw = json!({
            "client": "lazer",
            "state": { "name": "play" },
            "play": { "columns": [[10, 0, 0, 0, 0, 0], [0, 10, 0, 0, 0, 0], [5, 5, 0, 0, 0, 10], [0, 0, 0, 0, 0, 0]] },
        });
        let live = super::live_accuracy(&raw, None).unwrap();
        let col = |i: usize| &live["columns"][i];
        assert_eq!((col(0)["hand"].as_str(), col(0)["finger"].as_str()), (Some("left"), Some("middle")));
        assert_eq!((col(2)["hand"].as_str(), col(2)["finger"].as_str()), (Some("right"), Some("index")));
        assert_eq!(col(0)["acc"], 100.0);
        assert_eq!(col(2)["misses"], 10);
        assert!(col(3)["acc"].is_null(), "a column with nothing judged yet has no accuracy");
        // lazer weighs a perfect 305 and a great 300
        assert_eq!(live["hands"]["left"], 99.18);
        assert_eq!(live["hands"]["right"], 49.59);
        let menu = json!({ "state": { "name": "selectPlay" }, "play": { "columns": [[1, 0, 0, 0, 0, 0]] } });
        assert!(super::live_accuracy(&menu, None).is_none());
    }

    #[test]
    fn paths() {
        if cfg!(not(windows)) {
            assert_eq!(super::local_path("Z:\\home\\a\\osu!"), Some("/home/a/osu!".into()));
            assert_eq!(super::local_path("/home/a/osu!"), Some("/home/a/osu!".into()));
        }
        assert_eq!(super::local_path(""), None);
    }

    #[cfg(unix)]
    #[test]
    fn wine_drives() {
        let root = std::env::temp_dir().join(format!("hashi-wine-{}", std::process::id()));
        let game = root.join("Games").join("osu!");
        std::fs::create_dir_all(game.join("Songs")).unwrap();
        let prefix = root.join("prefix");
        std::fs::create_dir_all(prefix.join("dosdevices")).unwrap();
        std::os::unix::fs::symlink(&game, prefix.join("dosdevices").join("d:")).unwrap();
        let prefixes = [root.join("missing"), prefix.clone()];
        let d = prefix.join("dosdevices").join("d:");
        assert_eq!(super::wine_path("D:\\", &prefixes), Some(d.join("")));
        assert_eq!(super::wine_path("d:\\Songs", &prefixes), Some(d.join("Songs")));
        assert_eq!(super::wine_path("D:\\nope", &prefixes), None);
        assert_eq!(super::wine_path("C:\\osu!", &prefixes), None);
        assert_eq!(super::wine_path("Z:\\home\\a", &prefixes), Some("/home/a".into()));
        assert_eq!(super::wine_path("\\\\server\\x", &prefixes), None);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn songs_relative_to_the_game() {
        let game = std::path::Path::new("/games/osu!");
        assert_eq!(super::songs_path(game, "Songs"), Some(game.join("Songs")));
        assert_eq!(super::songs_path(game, "Maps\\Mania"), Some(game.join("Maps/Mania")));
        assert_eq!(super::songs_path(game, "/srv/songs"), Some("/srv/songs".into()));
        assert_eq!(super::songs_path(game, ""), None);
    }

    fn frame(client: &str, state: &str, live: f64) -> Value {
        json!({
            "client": client,
            "state": { "name": state },
            "play": { "mods": { "number": 0, "name": "" } },
            "beatmap": {
                "checksum": "0123456789abcdef0123456789abcdef",
                "mode": { "number": 3 },
                "time": { "live": live, "lastObject": 90_000.0 },
            },
        })
    }

    fn captured(frames: &[Value]) -> usize {
        let (b, dir) = crate::auth::tests::test_bridge("http://localhost:3000");
        for f in frames {
            super::on_frame(&b, f.clone());
        }
        let n = b.st().queue.items.len();
        std::fs::remove_dir_all(dir).ok();
        n
    }

    // in a snapshot, each one would have every open page draw itself again
    #[tokio::test]
    async fn live_accuracy_goes_only_to_the_pages_that_asked() {
        let (b, dir) = crate::auth::tests::test_bridge("http://localhost:3000");
        let mut all = b.events.subscribe();
        let mut asked = b.live_events.subscribe();
        let judged = |n: u32| {
            let mut f = frame("lazer", "play", 1_000.0);
            f["play"]["columns"] = json!([[n, 0, 0, 0, 0, 0], [0, 0, 0, 0, 0, 0], [0, 0, 0, 0, 0, 0], [0, 0, 0, 0, 0, 0]]);
            f
        };
        let settle = || tokio::time::sleep(std::time::Duration::from_millis(super::LIVE_EVERY_MS as u64 + 100));
        super::on_frame(&b, judged(1));
        settle().await;
        // the play starting is a snapshot's to tell
        while all.try_recv().is_ok() {}
        // too soon after the last to be sent, so it waits for a later frame
        super::on_frame(&b, judged(2));
        settle().await;
        super::on_frame(&b, judged(2));
        settle().await;
        assert!(all.try_recv().is_err());
        let sent: Vec<_> = std::iter::from_fn(|| asked.try_recv().ok()).filter(|m| m.starts_with("event: live\n")).collect();
        assert_eq!(sent.len(), 2);
        assert!(sent.iter().all(|m| m.starts_with("event: live
data: ")));
        assert!(sent[0].contains("\"judged\":1") && sent[1].contains("\"judged\":2"));
        std::fs::remove_dir_all(dir).ok();
    }

    #[tokio::test]
    async fn the_songs_clock_through_a_play() {
        let (b, dir) = crate::auth::tests::test_bridge("http://localhost:3000");
        let mut asked = b.live_events.subscribe();
        let clocks = |rx: &mut tokio::sync::broadcast::Receiver<std::sync::Arc<str>>| -> Vec<Value> {
            std::iter::from_fn(|| rx.try_recv().ok())
                .filter_map(|m| m.strip_prefix("event: clock\ndata: ").and_then(|d| serde_json::from_str::<Value>(d.trim()).ok()))
                .map(|v| v["clock"].clone())
                .collect()
        };
        // still loading, the song at its preview: nothing until the play is at its start
        super::on_frame(&b, frame("stable", "play", 40_000.0));
        assert!(clocks(&mut asked).is_empty());
        // the first reading goes as still, the next says it's moving
        super::on_frame(&b, frame("stable", "play", -500.0));
        super::on_frame(&b, frame("stable", "play", 1_000.0));
        // again too soon: nothing new
        super::on_frame(&b, frame("stable", "play", 1_100.0));
        let sent = clocks(&mut asked);
        assert_eq!(sent.len(), 2, "{sent:?}");
        assert_eq!((sent[0]["time"].as_f64(), sent[0]["paused"].as_bool()), (Some(-500.0), Some(true)));
        assert_eq!((sent[1]["time"].as_f64(), sent[1]["paused"].as_bool()), (Some(1_000.0), Some(false)));
        // a pause goes at once
        let mut paused = frame("stable", "play", 1_100.0);
        paused["game"] = json!({ "paused": true });
        super::on_frame(&b, paused);
        assert_eq!(clocks(&mut asked).last().map(|c| c["paused"].clone()), Some(json!(true)));
        super::on_frame(&b, frame("stable", "resultScreen", 1_100.0));
        assert_eq!(clocks(&mut asked), vec![Value::Null]);
        // lazer's loading screen the same
        super::on_frame(&b, frame("lazer", "selectPlay", 40_000.0));
        super::on_frame(&b, frame("lazer", "play", 40_500.0));
        assert!(clocks(&mut asked).is_empty());
        super::on_frame(&b, frame("lazer", "play", -1_500.0));
        assert_eq!(clocks(&mut asked).last().map(|c| c["time"].as_f64()), Some(Some(-1_500.0)));
        std::fs::remove_dir_all(dir).ok();
    }

    #[tokio::test]
    async fn hands_stay_on_the_plays_results() {
        let (b, dir) = crate::auth::tests::test_bridge("http://localhost:3000");
        let mut f = frame("stable", "play", 91_000.0);
        f["play"]["columns"] = json!([[5, 0, 0, 0, 0, 0], [0, 0, 0, 0, 0, 0], [0, 0, 0, 0, 0, 0], [0, 0, 0, 0, 0, 0]]);
        super::on_frame(&b, f);
        let judged = |b: &std::sync::Arc<crate::Bridge>| b.st().reader.live.as_ref().map(|l| l["judged"].clone());
        assert_eq!(judged(&b), Some(json!(5)));
        super::on_frame(&b, frame("stable", "resultScreen", 91_500.0));
        super::on_frame(&b, frame("stable", "resultScreen", 91_500.0));
        assert_eq!(judged(&b), Some(json!(5)));
        super::on_frame(&b, frame("stable", "selectPlay", 0.0));
        assert_eq!(judged(&b), None);
        // a score opened from song select isn't the play's
        super::on_frame(&b, frame("stable", "resultScreen", 0.0));
        assert_eq!(judged(&b), None);
        std::fs::remove_dir_all(dir).ok();
    }

    #[tokio::test]
    async fn room_plays_are_captured_when_finished() {
        let lazer = |state, live| frame("lazer", state, live);
        assert_eq!(captured(&[lazer("lobby", 0.0), lazer("play", 0.0), lazer("play", 30_000.0), lazer("play", 91_000.0), lazer("lobby", 91_500.0)]), 1);
        let stable = |state, live| frame("stable", state, live);
        assert_eq!(captured(&[stable("matchSetup", 0.0), stable("play", 91_000.0), stable("rankingVs", 91_500.0)]), 1);
        assert_eq!(captured(&[stable("matchSetup", 0.0), stable("play", 91_000.0), stable("rankingTeam", 91_500.0)]), 1);
    }

    #[tokio::test]
    async fn a_convert_counts_by_the_mode_played() {
        let convert = |state, live, played: i64| {
            let mut f = frame("stable", state, live);
            f["beatmap"]["mode"] = json!({ "number": 0 });
            f["play"]["mode"] = json!({ "number": played });
            f
        };
        assert_eq!(captured(&[convert("matchSetup", 0.0, 3), convert("play", 91_000.0, 3), convert("rankingVs", 91_500.0, 3)]), 1);
        assert_eq!(captured(&[convert("matchSetup", 0.0, 0), convert("play", 91_000.0, 0), convert("rankingVs", 91_500.0, 0)]), 0);
    }

    // torii's results are over the player, so they read as play, with the song back at the preview after it
    #[tokio::test]
    async fn torii_plays_finished_into_results_read_as_play() {
        let root = std::env::temp_dir().join(format!("hashi-torii-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(root.join("files")).unwrap();
        std::fs::write(root.join("torii.ini"), b"").unwrap();
        let songs = root.join("files").to_string_lossy().into_owned();
        let torii = |state, live| {
            let mut f = frame("lazer", state, live);
            f["folders"] = json!({ "songs": songs });
            f
        };
        assert_eq!(captured(&[torii("selectPlay", 0.0), torii("play", 0.0), torii("play", 30_000.0), torii("play", 91_000.0), torii("play", 12_000.0), torii("selectPlay", 12_100.0)]), 1);
        // play again from those results never leaves play
        assert_eq!(
            captured(&[torii("selectPlay", 0.0), torii("play", 0.0), torii("play", 91_000.0), torii("play", 0.0), torii("play", 91_000.0), torii("play", 12_000.0), torii("selectPlay", 12_100.0)]),
            2
        );
        // with its judgements, which stay up on those results
        let judged = |live, n: u32| {
            let mut f = torii("play", live);
            f["beatmap"]["stats"] = json!({ "judgements": { "all": 1000, "holdOff": 800, "invert": 1200 } });
            f["play"]["columns"] = json!([[n, 0, 0, 0, 0, 0], [0, 0, 0, 0, 0, 0], [0, 0, 0, 0, 0, 0], [0, 0, 0, 0, 0, 0]]);
            f
        };
        let play = [torii("selectPlay", 0.0), judged(0.0, 0), judged(91_000.0, 1000), judged(12_000.0, 1000), judged(91_000.0, 1000), judged(12_000.0, 1000)];
        assert_eq!(captured(&[&play[..], &[torii("selectPlay", 12_100.0)]].concat()), 1);
        assert_eq!(captured(&[&play[..], &[judged(0.0, 0), judged(91_000.0, 1000), judged(12_000.0, 1000), torii("selectPlay", 12_100.0)]].concat()), 2);
        // or the second attempt is quit partway
        assert_eq!(captured(&[torii("selectPlay", 0.0), torii("play", 0.0), torii("play", 91_000.0), torii("play", 0.0), torii("play", 30_000.0), torii("selectPlay", 30_100.0)]), 1);
        // song select's preview starts partway in, it looping past the last note isn't another play
        let mut frames = vec![torii("selectPlay", 0.0), torii("play", 0.0), torii("play", 91_000.0), torii("play", 12_000.0)];
        frames.extend([torii("play", 91_000.0), torii("play", 12_000.0), torii("play", 91_000.0), torii("play", 12_000.0)]);
        assert_eq!(captured(&frames), 1);
        // and a real attempt still counts after it
        frames.extend([torii("play", 0.0), torii("play", 91_000.0), torii("play", 12_000.0)]);
        assert_eq!(captured(&frames), 2);
        std::fs::remove_dir_all(&root).unwrap();
    }

    // lazer's own replay seeked back after its end isn't a new play
    #[tokio::test]
    async fn lazer_plays_are_not_kept_past_their_end() {
        let root = std::env::temp_dir().join(format!("hashi-lazer-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(root.join("files")).unwrap();
        let songs = root.join("files").to_string_lossy().into_owned();
        let lazer = |state, live| {
            let mut f = frame("lazer", state, live);
            f["folders"] = json!({ "songs": songs });
            f
        };
        assert_eq!(captured(&[lazer("selectPlay", 0.0), lazer("play", 91_000.0), lazer("play", 12_000.0), lazer("selectPlay", 12_100.0)]), 0);
        std::fs::remove_dir_all(&root).unwrap();
    }

    // a lazer play counted twice, NM then NC, the second time with no replay left for it
    #[tokio::test]
    async fn lazer_results_are_one_play() {
        let lazer = |state, live| frame("lazer", state, live);
        let play = [lazer("selectPlay", 0.0), lazer("play", 0.0), lazer("play", 91_000.0), lazer("resultScreen", 91_000.0)];
        assert_eq!(captured(&[&play[..], &[lazer("selectPlay", 0.0)]].concat()), 1);
        // play again for a moment, still at the end
        let mut frames = play.to_vec();
        frames.extend([lazer("play", 91_000.0), lazer("resultScreen", 91_000.0), lazer("selectPlay", 0.0)]);
        assert_eq!(captured(&frames), 1);
        // the replay from the results, left a few seconds in
        let mut frames = play.to_vec();
        frames.extend([lazer("play", 0.0), lazer("play", 4_000.0), lazer("resultScreen", 4_000.0), lazer("selectPlay", 0.0)]);
        assert_eq!(captured(&frames), 1);
        // a retry played through is another
        let mut frames = play.to_vec();
        frames.extend([lazer("play", 0.0), lazer("play", 91_000.0), lazer("resultScreen", 91_000.0), lazer("selectPlay", 0.0)]);
        assert_eq!(captured(&frames), 2);
    }

    // a results screen the reader doesn't name counts too, quitting at the end skips results
    #[tokio::test]
    async fn lazer_plays_quit_past_the_last_note_are_not_captured() {
        let lazer = |state, live| frame("lazer", state, live);
        assert_eq!(captured(&[lazer("selectPlay", 0.0), lazer("play", 0.0), lazer("play", 91_000.0), lazer("", 91_000.0), lazer("selectPlay", 0.0)]), 1);
        assert_eq!(captured(&[lazer("selectPlay", 0.0), lazer("play", 0.0), lazer("play", 91_000.0), lazer("selectPlay", 91_000.0)]), 0);
        assert_eq!(captured(&[lazer("selectPlay", 0.0), lazer("play", 0.0), lazer("play", 91_000.0), lazer("menu", 91_000.0)]), 0);
    }

    #[test]
    fn the_first_press_near_a_note_tells_the_global_offset() {
        // row 96 at 2 s, hit 10 ms late at 1.5x with the offset at 100 ms
        let ev = json!({ "inputs": [[0, true, -1.0, -1, 0.0], [0, true, 1.865, 96, 0.01]] });
        let ms = super::behind_ms(&ev, 1.5, |row| row as f64 / 48.0 * 1000.0).unwrap();
        assert!((ms - 150.0).abs() < 1e-6);
        assert_eq!(super::behind_ms(&json!({ "inputs": [[0, true, -1.0, -1, 0.0]] }), 1.5, |_| 0.0), None);
    }

    #[test]
    fn a_score_in_the_connected_name_is_your_own() {
        let check = |account: Option<&str>| {
            let mut raw = json!({ "replayPlayer": "Some One", "play": { "replay": true }, "resultsScreen": { "replay": true } });
            super::own_play(&mut raw, account.map(String::from));
            (raw["play"]["replay"] == true, raw["resultsScreen"]["replay"] == true)
        };
        assert_eq!(check(Some("some_one")), (false, false));
        assert_eq!(check(Some("another")), (true, true));
        assert_eq!(check(None), (true, true));
    }

    // lazer's time is the song's own, which stops where its audio ends: a map can have notes after that
    #[tokio::test]
    async fn lazer_plays_of_songs_that_end_before_their_notes_count() {
        let judged = |state, live, n: u32| {
            let mut f = frame("lazer", state, live);
            f["beatmap"]["stats"] = json!({ "judgements": { "all": 1000, "holdOff": 800, "invert": 1200 } });
            if n > 0 {
                f["play"]["columns"] = json!([[n, 0, 0, 0, 0, 0], [0, 0, 0, 0, 0, 0], [0, 0, 0, 0, 0, 0], [0, 0, 0, 0, 0, 0]]);
            }
            f
        };
        let start = [judged("selectPlay", 40_000.0, 0), judged("play", 0.0, 0), judged("play", 60_000.0, 700)];
        let then = |rest: &[Value]| captured(&[&start[..], rest].concat());
        assert_eq!(then(&[judged("play", 88_000.0, 1000), judged("resultScreen", 88_000.0, 0), judged("selectPlay", 88_000.0, 0)]), 1);
        assert_eq!(then(&[judged("play", 88_000.0, 1000), judged("lobby", 88_000.0, 0)]), 1);
        // the last reading came just before the last notes, and lazer has results of finished plays only
        assert_eq!(then(&[judged("play", 88_000.0, 990), judged("resultScreen", 88_000.0, 0), judged("selectPlay", 88_000.0, 0)]), 1);
        // a room left just before the end has no results
        assert_eq!(then(&[judged("play", 88_000.0, 990), judged("lobby", 88_000.0, 0)]), 0);
        assert_eq!(then(&[judged("play", 88_000.0, 1000), judged("selectPlay", 88_000.0, 0)]), 0);
        // the next one loading, with the judgements of the one before still there
        let loading = [judged("play", 88_000.0, 1000), judged("lobby", 88_000.0, 0), judged("play", 0.0, 1000), judged("lobby", 0.0, 0)];
        assert_eq!(then(&loading), 1);
        // read only from partway in, as when Hashi is opened during it
        assert_eq!(captured(&[judged("play", 60_000.0, 700), judged("play", 88_000.0, 1000), judged("resultScreen", 88_000.0, 0), judged("selectPlay", 88_000.0, 0)]), 1);
        let inverted = |state, live, n| {
            let mut f = judged(state, live, n);
            f["play"]["mods"]["name"] = json!("DTIN");
            f
        };
        let start_inverted = [judged("lobby", 0.0, 0), inverted("play", 0.0, 0)];
        // these change how many judgements there are
        assert_eq!(captured(&[&start_inverted[..], &[inverted("play", 60_000.0, 1000), judged("lobby", 60_000.0, 0)]].concat()), 0);
        assert_eq!(captured(&[&start_inverted[..], &[inverted("play", 86_000.0, 1200), judged("lobby", 86_000.0, 0)]].concat()), 1);
        // Invert drops the ends of the last holds, so its results come before the map's end
        assert_eq!(captured(&[&start_inverted[..], &[inverted("play", 86_000.0, 1100), judged("resultScreen", 86_000.0, 0), judged("selectPlay", 86_000.0, 0)]].concat()), 1);
        // the last reading missed the map, its time and its mods
        let mut blind = judged("play", 0.0, 0);
        blind["beatmap"] = json!({});
        blind["play"] = json!({});
        for rest in [[judged("play", 91_000.0, 0), blind.clone()], [judged("play", 80_000.0, 0), blind.clone()]] {
            assert_eq!(then(&[&rest[..], &[judged("resultScreen", 91_000.0, 0), judged("selectPlay", 91_000.0, 0)]].concat()), 1);
        }
        assert_eq!(then(&[judged("play", 80_000.0, 0), blind, judged("selectPlay", 80_000.0, 0)]), 0);
        // a replay's are never a play
        let mut replay = judged("play", 88_000.0, 1000);
        replay["play"]["replay"] = json!(true);
        assert_eq!(then(&[replay, judged("resultScreen", 88_000.0, 0), judged("selectPlay", 88_000.0, 0)]), 0);
    }

    #[tokio::test]
    async fn room_plays_left_partway_are_not() {
        let lazer = |state, live| frame("lazer", state, live);
        assert_eq!(captured(&[lazer("lobby", 0.0), lazer("play", 30_000.0), lazer("lobby", 30_100.0)]), 0);
        let stable = |state, live| frame("stable", state, live);
        assert_eq!(captured(&[stable("matchSetup", 0.0), stable("play", 30_000.0), stable("matchSetup", 30_100.0)]), 0);
    }
}
