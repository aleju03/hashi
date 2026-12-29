// the reader as a program of its own, which Hashi runs. it prints a JSON line each time what osu!
// shows changes, and one a second while nothing does: { phase, reason, pid, client, version, screen, frame }, frame in the
// shape tosu's websocket sent. the play's key presses go on lines of their own, { keys: { reset,
// frames: [[time, keys], ...] } }, reset when they start over. it leaves once its stdin closes. on linux only this file needs
// cap_sys_ptrace, not the app with its webview
use std::io::{BufRead, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use osu_reader::osu::beatmap_file::BeatmapFile;
use osu_reader::osu::lazer::lost;
use osu_reader::osu::lazer::score::{HitEventLog, ReplayFrameLog};
use osu_reader::osu::model::{Client, Hits, Snapshot};
use serde_json::{json, Value};

const TICK: Duration = Duration::from_millis(100);
const HEARTBEAT: Duration = Duration::from_secs(1);
// osu!'s mod bit for ScoreV2, which weighs a perfect above a 300 as lazer does
const SCORE_V2: u64 = 1 << 29;

fn main() {
    std::thread::spawn(|| {
        for _ in std::io::stdin().lock().lines() {}
        std::process::exit(0);
    });
    let hits = Arc::new(HitEventLog::new());
    let presses = Arc::new(ReplayFrameLog::new());
    let reader = osu_reader::spawn_osu_reader(hits.clone(), presses.clone());
    let etterna = Arc::new(Mutex::new(None));
    let ett_events = Arc::new(Mutex::new(EttEvents::default()));
    watch_etterna(etterna.clone(), ett_events.clone());
    let mut last = String::new();
    let mut said = Instant::now() - HEARTBEAT;
    let mut config = Config::default();
    let mut columns = Columns::default();
    let mut was_playing = false;
    let mut map_file = None;
    loop {
        let state = reader.state();
        // a new play: the last one's counts go, before its own come in
        let playing = state.snapshot.as_ref().and_then(|s| s.state_name.as_deref()) == Some("play");
        if playing && !was_playing {
            columns.0.clear();
        }
        was_playing = playing;
        columns.take(&hits);
        let frame = match (state.phase.as_str(), state.snapshot, state.packet) {
            ("healthy", Some(snapshot), Some(packet)) => {
                let mut raw = frame(&snapshot, packet, &mut map_file);
                config.fill(&snapshot, &mut raw);
                columns.fill(&mut raw);
                // when the song's time was read, for following it live. only in play, it changes with every read
                if playing && raw.pointer("/beatmap/time").is_some_and(Value::is_object) {
                    raw["beatmap"]["time"]["readAt"] = json!(state.frame_at_ms);
                }
                Some(raw)
            }
            _ => None,
        };
        let ett = etterna.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let screen = state.lazer.as_ref().map(|l| {
            let why = lost::unread_screen(&l.gaps);
            let unknown = why.and_then(lost::unknown_screen);
            json!({ "unread": why.filter(|_| unknown.is_none()), "unknown": unknown, "details": l.details, "looked": l.looked, "moved": l.moved })
        });
        let line = json!({ "phase": state.phase, "reason": state.reason, "pid": state.pid, "client": state.client, "version": state.version, "screen": screen, "frame": frame, "etterna": ett }).to_string();
        let keys = presses.drain();
        let keys = (keys.reset || !keys.frames.is_empty()).then(|| {
            let frames: Vec<_> = keys.frames.iter().map(|f| json!([f.time, f.keys])).collect();
            json!({ "keys": { "reset": keys.reset, "frames": frames } }).to_string()
        });
        let ett_events = std::mem::take(&mut *ett_events.lock().unwrap_or_else(|e| e.into_inner()));
        let keys = match (keys, ett_events.line()) {
            (Some(k), Some(e)) => Some(format!("{k}\n{e}")),
            (k, e) => k.or(e),
        };
        let changed = line != last || said.elapsed() >= HEARTBEAT;
        if changed || keys.is_some() {
            let mut out = std::io::stdout().lock();
            let mut write = |l: &str| writeln!(out, "{l}");
            let sent = (if changed { write(&line) } else { Ok(()) }).and_then(|_| keys.as_deref().map_or(Ok(()), &mut write));
            if sent.and_then(|_| out.flush()).is_err() {
                return;
            }
            if changed {
                last = line;
                said = Instant::now();
            }
        }
        std::thread::sleep(TICK);
    }
}

// an Etterna play's notes judged and keys pressed since the last line, on a line of their own:
// { etterna_events: { reset, judged: [[row, column, offset ms or null]], inputs: [[column, press, seconds, nearest
// note's row, seconds from it]], scale } }, reset when a play starts over
#[derive(Default)]
struct EttEvents {
    reset: bool,
    judged: Vec<Value>,
    inputs: Vec<Value>,
    scale: f32,
    // the chart as played, once a play: per track [row, TapNoteType, length in rows]
    notes: Option<Value>,
}

impl EttEvents {
    fn line(&self) -> Option<String> {
        (self.reset || !self.judged.is_empty() || !self.inputs.is_empty() || self.notes.is_some()).then(|| {
            let mut v = json!({ "reset": self.reset, "judged": self.judged, "inputs": self.inputs, "scale": self.scale });
            if let Some(n) = &self.notes {
                v["notes"] = n.clone();
            }
            json!({ "etterna_events": v }).to_string()
        })
    }
}

// Etterna beside osu!: what it shows, or { unread } when it's open but can't be read, "access" or a
// "version" with no layout here, with its build, where it runs from and the versions that are read
#[cfg(any(target_os = "linux", windows))]
fn watch_etterna(out: Arc<Mutex<Option<Value>>>, events: Arc<Mutex<EttEvents>>) {
    use osu_reader::etterna::{attach, release_in, standing, AttachError, Reader, Release, Standing, BUILDS};
    let set = move |v: Option<Value>| *out.lock().unwrap_or_else(|e| e.into_inner()) = v;
    // an exe's version is read once: a retry every two seconds would read hundreds of MB each time
    let mut scanned: Option<(std::path::PathBuf, Option<std::time::SystemTime>, Option<Release>)> = None;
    // `scan`: whether an unknown build's executable may be read for its version, not before the
    // first line, which the version waits for otherwise
    let mut tried = move |e: AttachError, scan: bool| match e {
        AttachError::NotRunning => None,
        AttachError::NoAccess => Some(json!({ "unread": "access" })),
        AttachError::UnknownBuild(build, exe) => {
            let mut reads: Vec<&str> = BUILDS.iter().filter(|b| b.msvc == cfg!(windows)).map(|b| b.number()).collect();
            reads.dedup();
            let modified = std::fs::metadata(&exe).and_then(|m| m.modified()).ok();
            if scan && !scanned.as_ref().is_some_and(|(p, m, _)| *p == exe && *m == modified) {
                scanned = Some((exe.clone(), modified, release_in(&exe)));
            }
            let release = scanned.as_ref().filter(|(p, m, _)| *p == exe && *m == modified).and_then(|(_, _, r)| r.as_ref());
            let standing = release.map(|r| match standing(r, cfg!(windows)) {
                Standing::Newer => "newer",
                Standing::Older => "older",
                Standing::Unofficial => "unofficial",
            });
            Some(json!({
                "unread": "version", "build": build, "exe": exe, "reads": reads,
                "release": release.map(|r| &r.number), "commits": release.map(|r| r.commits), "standing": standing,
            }))
        }
    };
    // the first line already says whether it's there
    let mut first = Some(attach());
    if let Some(Err(e)) = first.take_if(|a| a.is_err()) {
        set(tried(e, false));
        first = None;
    }
    std::thread::spawn(move || loop {
        let process = match first.take().unwrap_or_else(attach) {
            Ok(p) => p,
            Err(e) => {
                set(tried(e, true));
                std::thread::sleep(Duration::from_secs(2));
                continue;
            }
        };
        let reader = Reader { mem: &process, base: process.base, layout: process.layout };
        let (mut playing, mut judged, mut inputs, mut notes_read) = (false, 0u64, 0u64, false);
        while process.alive() {
            if let Some(mut s) = reader.snapshot() {
                let now_playing = s.screen.contains("Gameplay");
                // the song select's preview would make every line a new one
                if !now_playing {
                    s.music_seconds = 0.0;
                }
                if now_playing {
                    let mut e = events.lock().unwrap_or_else(|e| e.into_inner());
                    // a new play, or the same one restarted: its lists start over
                    let shorter = reader.judged_since(u64::MAX).is_some_and(|(n, _)| n < judged) || reader.inputs_since(u64::MAX).is_some_and(|(n, _)| n < inputs);
                    if !playing || shorter {
                        (judged, inputs, notes_read) = (0, 0, false);
                        *e = EttEvents { reset: true, ..Default::default() };
                    }
                    e.scale = s.play.timing_scale;
                    if !notes_read {
                        if let Some(tracks) = reader.played_notes().filter(|t| t.iter().any(|t| !t.is_empty())) {
                            notes_read = true;
                            e.notes = Some(json!(tracks));
                        }
                    }
                    if let Some((n, list)) = reader.judged_since(judged) {
                        judged = n;
                        e.judged.extend(list.iter().map(|j| json!([j.row, j.column, j.offset_ms])));
                    }
                    if let Some((n, list)) = reader.inputs_since(inputs) {
                        inputs = n;
                        e.inputs.extend(list.iter().map(|i| json!([i.column, i.press, i.song_seconds, i.nearest_row, i.nearest_offset])));
                    }
                }
                playing = now_playing;
                let mut v = serde_json::to_value(&s).ok();
                if let Some(v) = v.as_mut() {
                    v["version"] = json!(process.layout.version);
                    // an older build is read, and the player told of the newest
                    if process.layout.number() != process.layout.newest() {
                        v["update"] = json!(process.layout.newest());
                    }
                    v["exe"] = json!(process.exe);
                }
                set(v);
            }
            std::thread::sleep(TICK);
        }
        set(None);
    });
}

#[cfg(not(any(target_os = "linux", windows)))]
fn watch_etterna(_: Arc<Mutex<Option<Value>>>, _: Arc<Mutex<EttEvents>>) {}

// what the reader leaves out that Hashi reads: the map's mode and key count, accuracy, whether the
// results are a replay's, and file paths with this system's separator
// as a play ends the reader misses the map for a moment and gives its last good read, which has the
// map but not its file: `map_file` is what the last map's file said
fn frame(snapshot: &Snapshot, mut raw: Value, map_file: &mut Option<MapFile>) -> Value {
    let checksum = raw.pointer("/beatmap/checksum").cloned().unwrap_or(Value::Null);
    if let Some(file) = &snapshot.beatmap_file {
        *map_file = Some(MapFile::of(checksum.clone(), file));
    }
    if let Some(file) = map_file.as_ref().filter(|f| !checksum.is_null() && f.checksum == checksum) {
        raw["beatmap"]["mode"] = json!({ "number": file.mode });
        if let Some(cs) = file.cs {
            raw["beatmap"]["stats"]["cs"] = json!({ "original": cs, "converted": cs });
        }
        if let Some(n) = &file.judgements {
            raw["beatmap"]["stats"]["judgements"] = n.clone();
        }
        // a map can come with only its original title and artist
        for (key, name) in [("title", &file.title), ("artist", &file.artist)] {
            if !name.is_empty() && raw["beatmap"][key].as_str().is_none_or(str::is_empty) {
                raw["beatmap"][key] = json!(name);
            }
        }
    }
    let v2 = |raw: &Value, key: &str| raw.pointer(&format!("/{key}/mods/number")).and_then(Value::as_u64).is_some_and(|m| m & SCORE_V2 != 0);
    let lazer = snapshot.client == Some(Client::Lazer);
    if let Some(hits) = &snapshot.play_hits {
        raw["play"]["accuracy"] = json!(accuracy(hits, lazer || v2(&raw, "play")));
    }
    if let Some(hits) = &snapshot.result_hits {
        raw["resultsScreen"]["accuracy"] = json!(accuracy(hits, lazer || v2(&raw, "resultsScreen")));
        if snapshot.replay {
            raw["resultsScreen"]["replay"] = json!(true);
        }
    }
    if snapshot.replay && snapshot.state_name.as_deref() == Some("play") {
        raw["play"]["replay"] = json!(true);
    }
    if let Some(player) = &snapshot.replay_player {
        raw["replayPlayer"] = json!(player);
    }
    // stable counts retries, not replays watched: what tells the two apart when the results match
    if let Some(retries) = snapshot.retries.filter(|_| snapshot.state_name.as_deref() == Some("play")) {
        raw["play"]["retries"] = json!(retries);
    }
    // a convert's file says osu!, what's played says mania
    if let Some(mode) = snapshot.play_mode.filter(|_| snapshot.state_name.as_deref() == Some("play")) {
        raw["play"]["mode"] = json!({ "number": mode });
    }
    if let Some(menu) = snapshot.pause_menu {
        raw["game"]["pauseMenu"] = json!(menu);
    }
    if let Some(health) = snapshot.health {
        raw["game"]["health"] = json!(health);
    }
    if snapshot.failed == Some(true) {
        raw["game"]["failed"] = json!(true);
    }
    if !cfg!(windows) {
        for key in ["/files/beatmap", "/files/background", "/files/audio"] {
            if let Some(path) = raw.pointer_mut(key) {
                if let Some(s) = path.as_str() {
                    *path = json!(s.replace('\\', "/"));
                }
            }
        }
    }
    raw
}

struct MapFile {
    checksum: Value,
    title: String,
    artist: String,
    mode: i32,
    cs: Option<f64>,
    judgements: Option<Value>,
}

impl MapFile {
    fn of(checksum: Value, file: &BeatmapFile) -> MapFile {
        let (n, holds) = (file.first_last.object_count, file.first_last.holds);
        let either = |name: &str, unicode: &str| if name.is_empty() { unicode } else { name }.to_string();
        MapFile {
            checksum,
            title: either(&file.header.title, &file.header.title_unicode),
            artist: either(&file.header.artist, &file.header.artist_unicode),
            mode: file.header.mode,
            cs: file.header.circle_size,
            // a hold is judged at both ends. Hold Off leaves only its start, Invert makes holds between a
            // column's notes and drops its last
            judgements: file.is_mania().then(|| json!({ "all": n + holds, "holdOff": n, "invert": 2 * n.saturating_sub(file.columns_used) })),
        }
    }
}

// the play's judgements so far, by column: [perfect, great, good, ok, meh, miss]
#[derive(Default)]
struct Columns(Vec<[u32; 6]>);

const MAX_COLUMNS: usize = 18;

impl Columns {
    fn take(&mut self, hits: &HitEventLog) {
        let batch = hits.drain();
        if batch.reset {
            self.0.clear();
        }
        for event in batch.events {
            // the game's own judgement numbers, 6 for a perfect down to 1 for a miss
            let (Ok(column), Ok(result)) = (usize::try_from(event.col), usize::try_from(event.result)) else { continue };
            if column >= MAX_COLUMNS || !(1..=6).contains(&result) {
                continue;
            }
            if self.0.len() <= column {
                self.0.resize(column + 1, [0; 6]);
            }
            self.0[column][6 - result] += 1;
        }
    }

    fn fill(&self, raw: &mut Value) {
        if raw.pointer("/state/name").and_then(Value::as_str) != Some("play") || self.0.is_empty() {
            return;
        }
        let keys = raw.pointer("/beatmap/stats/cs/converted").and_then(Value::as_f64).map_or(0, |k| k as usize);
        let mut columns = self.0.clone();
        if (1..=MAX_COLUMNS).contains(&keys) && columns.len() < keys {
            columns.resize(keys, [0; 6]);
        }
        raw["play"]["columns"] = json!(columns);
    }
}

// what the game keeps in its own settings rather than where the reader looks: stable's skin, and
// lazer's account. read again every so often, stable writes its .cfg when a setting changes or it closes
#[derive(Default)]
struct Config {
    read_at: Option<Instant>,
    // the game's folder it was read for
    from: Option<(Client, String)>,
    skin: Option<String>,
    name: Option<String>,
}

const CONFIG_EVERY: Duration = Duration::from_secs(10);

impl Config {
    fn fill(&mut self, snapshot: &Snapshot, raw: &mut Value) {
        let folder = match snapshot.client {
            Some(Client::Stable) => snapshot.game_folder.clone().map(|dir| (Client::Stable, dir)),
            Some(Client::Lazer) => snapshot.songs_folder.clone().map(|files| (Client::Lazer, files)),
            None => None,
        };
        if folder != self.from || self.read_at.is_none_or(|at| at.elapsed() >= CONFIG_EVERY) {
            let file = folder.as_ref().and_then(|(client, dir)| match client {
                Client::Stable => osu_reader::osu::stable_cfg(Path::new(dir)),
                Client::Lazer => Path::new(dir).parent().map(|dir| dir.join("game.ini")),
            });
            let text = file.and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
            let value = |key: &str| {
                text.lines().find_map(|line| {
                    let (k, v) = line.split_once('=')?;
                    (k.trim() == key).then(|| v.trim().to_string()).filter(|v| !v.is_empty())
                })
            };
            self.skin = value("Skin");
            self.name = value("Username");
            self.from = folder;
            self.read_at = Some(Instant::now());
        }
        if snapshot.client == Some(Client::Stable) && raw.pointer("/folders/skin").is_none() {
            if let Some(skin) = &self.skin {
                raw["folders"]["skin"] = json!(skin);
            }
        }
        // stable's .cfg keeps whatever was last typed into its login box, lazer's the account it signs in with
        if let Some(name) = self.name.as_ref().filter(|_| snapshot.client == Some(Client::Lazer)) {
            raw["profile"]["name"] = json!(name);
        }
    }
}

// in percent. stable's scores a 300 and a perfect alike, lazer and ScoreV2 a perfect a little higher
fn accuracy(h: &Hits, perfect_counts_more: bool) -> f64 {
    let total: f64 = [h.geki, h.n300, h.katu, h.n100, h.n50, h.miss].into_iter().map(f64::from).sum();
    if total == 0.0 {
        return 0.0;
    }
    let top = if perfect_counts_more { 305.0 } else { 300.0 };
    let points = top * f64::from(h.geki) + 300.0 * f64::from(h.n300) + 200.0 * f64::from(h.katu) + 100.0 * f64::from(h.n100) + 50.0 * f64::from(h.n50);
    100.0 * points / (top * total)
}

#[cfg(test)]
mod tests {
    use super::*;
    use osu_reader::osu::beatmap_file;

    #[test]
    fn a_map_without_a_title_goes_by_its_original_one() {
        let map = |title: &str| {
            let text = format!("osu file format v14\n[General]\nMode: 3\n[Metadata]\nTitle:{title}\nTitleUnicode:原題\nArtist:\nArtistUnicode:\n");
            let snapshot = Snapshot { beatmap_file: Some(beatmap_file::parse(&text)), ..Default::default() };
            let read = if title.is_empty() { json!({ "checksum": "a" }) } else { json!({ "checksum": "a", "title": title }) };
            frame(&snapshot, json!({ "beatmap": read }), &mut None)["beatmap"].clone()
        };
        assert_eq!(map("")["title"], "原題");
        assert_eq!(map("Yu Sheng")["title"], "Yu Sheng");
        assert!(map("")["artist"].is_null());
        assert_eq!(map("")["mode"]["number"], 3);
    }
}
