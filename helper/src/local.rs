// The plays osu! already had saved, sent behind the new ones. What's being sent is kept on disk, so it
// goes on after a restart.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::task::JoinSet;

use crate::auth::{self, api, Fail, Req};
use crate::types::{Binding, Item, Play};
use crate::{log, now_ms, osr, queue, replays, Bridge, AUTOMATED_MODS};

mod bundle;

// .NET ticks (year 1) to the FILETIME ones (1601) in a replay's file name
const FILETIME_TICKS: i64 = 504_911_232_000_000_000;

#[derive(Default)]
pub(crate) struct Local {
    scanning: bool,
    // "files", "maps", then "site"
    doing: Option<&'static str>,
    // (done, of) while asking the site
    checked: (usize, usize),
    found: BTreeMap<String, usize>,
    // lazer is here, but its database couldn't be read
    unread: bool,
    plays: HashMap<String, Saved>,
    job: Option<Job>,
    jobs: u64,
    scans: u64,
    known: Option<Known>,
}

// The replays the site already has for one account, so a search neither reads them nor asks about them
// again. By the start of a hash of the file's name: osu! names every replay for its play alone. Dropped
// after a while, so a play gone from the site comes back, and with the connection: what was still waiting
// there when it ended has to be sent again
struct Known {
    account: String,
    connection: u64,
    since: i64,
    keys: HashMap<u64, KnownPlay>,
    changed: bool,
}

// all 0 for a copy
#[derive(Clone, Copy, Default, PartialEq)]
struct KnownPlay {
    // without these the site's best of a map is gone from the next search, and its second best looks
    // like the best
    combo: u64,
    accuracies: [u32; 2],
    // for one made in lazer, see leave_out_converted. 0 for stable's
    original: u64,
    at: i64,
}

const KNOWN_FOR_MS: i64 = 30 * 24 * 3600 * 1000;
// marks the file of a copy, as lazer keeps the replays it took over from stable: skipped without being
// counted, its play already counts once
const COPY: u64 = 1 << 63;

fn start_of_hash(text: &str) -> u64 {
    use sha2::Digest;
    u64::from_le_bytes(sha2::Sha256::digest(text.as_bytes())[..8].try_into().unwrap())
}

fn file_key(file: &Path) -> Option<u64> {
    let name = file.file_name()?.to_string_lossy().to_lowercase();
    Some(start_of_hash(&name) & !COPY)
}

fn account_key(a: &Binding) -> String {
    replays::sha256_hex(format!("{}\n{}\n{}", a.issuer, a.environment, a.user_id).as_bytes())[..16].to_string()
}

fn connection_key(a: &Binding) -> u64 {
    start_of_hash(&a.installation_id.to_string())
}

fn known_file(b: &Bridge, account: &str) -> PathBuf {
    b.env.data_dir.join(format!("local-known-{account}.list"))
}

// a play in that file: key, combo, both accuracies, original and its time
const KNOWN_BYTES: usize = 40;

// the account's list, read in if it isn't already
async fn load_known(b: &Arc<Bridge>, account: &Binding) {
    let (account, connection) = (account_key(account), connection_key(account));
    if b.st().local.known.as_ref().is_some_and(|k| k.account == account && k.connection == connection) {
        return;
    }
    let file = known_file(b, &account);
    // 1.3's, without the accuracies, 1.3.2's, with stable's copies of lazer plays among the best, and
    // 1.3.4's, kept from one connection to the next
    for old in ["bin", "dat", "plays"] {
        let _ = tokio::fs::remove_file(file.with_extension(old)).await;
    }
    let bytes = tokio::fs::read(file).await.unwrap_or_default();
    let head = |at: usize| bytes.get(at..at + 8).and_then(|s| s.try_into().ok()).map(u64::from_le_bytes);
    let since = head(0).filter(|_| head(8) == Some(connection)).map(|at| at as i64).filter(|at| now_ms() - at < KNOWN_FOR_MS);
    let keys = match since {
        Some(_) => bytes[16..].as_chunks::<KNOWN_BYTES>().0.iter().map(|k| {
            let long = |at: usize| u64::from_le_bytes(k[at..at + 8].try_into().unwrap());
            let short = |at: usize| u32::from_le_bytes(k[at..at + 4].try_into().unwrap());
            (long(0), KnownPlay { combo: long(8), accuracies: [short(16), short(20)], original: long(24), at: long(32) as i64 })
        }).collect(),
        None => HashMap::new(),
    };
    b.st().local.known = Some(Known { account, connection, since: since.unwrap_or_else(now_ms), keys, changed: false });
}

fn add_known(local: &mut Local, account: &Binding, p: &Saved) {
    let (account, connection) = (account_key(account), connection_key(account));
    let Some(k) = local.known.as_mut().filter(|k| k.account == account && k.connection == connection) else { return };
    // from a job 1.3 left on disk: read again on the next search
    if p.combo == 0 {
        return;
    }
    let original = if p.client == "lazer" { p.whose() } else { 0 };
    let of = p.key.map(|key| (key, KnownPlay { combo: p.combo, accuracies: p.accuracies, original, at: p.at }));
    for (key, play) in of.into_iter().chain(p.copies.iter().map(|c| (c | COPY, KnownPlay::default()))) {
        k.changed |= k.keys.insert(key, play) != Some(play);
    }
}

async fn save_known(b: &Arc<Bridge>) {
    static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _turn = TURN.lock().await;
    let (file, bytes) = {
        let mut s = b.st();
        let Some(k) = s.local.known.as_mut().filter(|k| k.changed) else { return };
        k.changed = false;
        let mut bytes = Vec::with_capacity(16 + k.keys.len() * KNOWN_BYTES);
        bytes.extend(k.since.to_le_bytes());
        bytes.extend(k.connection.to_le_bytes());
        for (key, KnownPlay { combo, accuracies: [stable, v2], original, at }) in &k.keys {
            bytes.extend(key.to_le_bytes());
            bytes.extend(combo.to_le_bytes());
            bytes.extend(stable.to_le_bytes());
            bytes.extend(v2.to_le_bytes());
            bytes.extend(original.to_le_bytes());
            bytes.extend(at.to_le_bytes());
        }
        (known_file(b, &k.account), bytes)
    };
    if let Err(e) = crate::write_file(&file, &bytes).await {
        log!("local plays: couldn't keep which ones the site has: {e}");
    }
}

#[derive(Serialize, Deserialize)]
struct Job {
    #[serde(skip)]
    number: u64,
    // tells whose steps are in STEPS
    #[serde(default)]
    id: String,
    account: Binding,
    plays: Vec<Saved>,
    // (play, submission id) whose files the site has, without a result yet
    sent: Vec<(String, String)>,
    // the ones the site took but doesn't count, which can change once it has gone through the rest
    #[serde(default)]
    held: Vec<(String, String)>,
    // (play, result, what the site said), in the order they came. For a taken one, the osu! score that has it
    results: Vec<(String, String, Option<String>)>,
    // the stored files of the ones going up, once for each play that uses them
    #[serde(skip)]
    blobs: Vec<String>,
    paused: bool,
    // the rest aren't sent, the results of those that were still come
    stopped: bool,
    #[serde(skip)]
    over: bool,
    #[serde(skip)]
    wait_until: i64,
    // on disk whole, and what happened since that isn't there yet
    #[serde(skip)]
    kept: bool,
    #[serde(skip)]
    steps: Vec<Step>,
}

#[derive(Serialize, Deserialize, Clone)]
enum Step {
    Sent(String, String),
    Again(String),
    Held(String),
    Over(String, String, Option<String>),
    Paused(bool),
    Stopped,
}

impl Job {
    fn take(&mut self, step: Step) {
        self.apply(step.clone());
        self.steps.push(step);
    }

    // the same steps can come twice, if it closed between writing the whole job and starting them over
    fn apply(&mut self, step: Step) {
        match step {
            Step::Sent(id, submission) => {
                self.sent.retain(|(x, _)| *x != id);
                self.sent.push((id, submission));
            }
            Step::Again(id) => self.sent.retain(|(x, _)| *x != id),
            Step::Held(id) => {
                if let Some(at) = self.sent.iter().position(|(x, _)| *x == id) {
                    let play = self.sent.remove(at);
                    self.held.push(play);
                }
            }
            Step::Over(id, result, message) => {
                self.sent.retain(|(x, _)| *x != id);
                self.held.retain(|(x, _)| *x != id);
                self.results.push((id, result, message));
            }
            Step::Paused(paused) => self.paused = paused,
            Step::Stopped => self.stopped = true,
        }
    }

    // the ones from before it was closed
    fn replay(&mut self, steps: Vec<Step>) {
        let mut over: HashSet<String> = self.results.iter().map(|(id, ..)| id.clone()).collect();
        // where each one ended up, as going through them one by one takes too long with many
        let mut on_site: HashMap<String, (String, bool)> = HashMap::new();
        let mut order = vec![];
        for (list, held) in [(&mut self.sent, false), (&mut self.held, true)] {
            for (id, submission) in std::mem::take(list) {
                order.push(id.clone());
                on_site.insert(id, (submission, held));
            }
        }
        for step in steps {
            match step {
                Step::Sent(id, submission) if !over.contains(&id) => {
                    order.push(id.clone());
                    on_site.insert(id, (submission, false));
                }
                Step::Again(id) => drop(on_site.remove(&id)),
                Step::Held(id) => {
                    if let Some(x) = on_site.get_mut(&id) {
                        x.1 = true;
                    }
                }
                Step::Over(id, result, message) => {
                    on_site.remove(&id);
                    if over.insert(id.clone()) {
                        self.results.push((id, result, message));
                    }
                }
                Step::Paused(_) | Step::Stopped => self.apply(step),
                Step::Sent(..) => {}
            }
        }
        for id in order {
            if let Some((submission, held)) = on_site.remove(&id) {
                (if held { &mut self.held } else { &mut self.sent }).push((id, submission));
            }
        }
    }
}

impl Local {
    pub(crate) fn sending(&self) -> bool {
        self.job.as_ref().is_some_and(|j| !j.stopped && !j.over)
    }

    fn busy(&self) -> bool {
        self.job.as_ref().is_some_and(|j| !j.over)
    }

    pub(crate) fn wait(&mut self, ms: i64) {
        if let Some(j) = &mut self.job {
            j.wait_until = now_ms() + ms;
        }
    }

    pub(crate) fn blobs(&self) -> impl Iterator<Item = &String> {
        self.job.iter().flat_map(|j| &j.blobs)
    }
}

pub(crate) struct Limits {
    check_items: usize,
    check_every_ms: u64,
    in_flight: usize,
    every_ms: i64,
    // how many results to ask for at once and how often, where the site answers that
    status: Option<(usize, i64)>,
    // plays and bytes in one go, where the site takes many at once
    bundle: Option<(usize, usize)>,
}

// None: the site doesn't take them
pub(crate) fn limits(caps: Option<&Value>) -> Option<Limits> {
    let l = caps?.get("local_import").filter(|l| l.get("enabled") == Some(&Value::Bool(true)))?;
    let n = |k: &str, usual: u64| l.get(k).and_then(Value::as_u64).filter(|n| *n > 0).unwrap_or(usual);
    Some(Limits {
        check_items: n("check_max_items", 200).min(1000) as usize,
        check_every_ms: 60_000 / n("checks_per_minute", 30).min(600),
        in_flight: n("max_in_flight", 32) as usize,
        every_ms: 60_000 / n("reservations_per_minute", 12).min(600) as i64,
        status: l.get("status_max_items").and_then(Value::as_u64).filter(|n| *n > 0).map(|max| (max.min(1000) as usize, n("status_poll_seconds", 30).clamp(1, 600) as i64 * 1000)),
        bundle: l.get("bundle").and_then(|l| {
            let n = |k: &str| l.get(k).and_then(Value::as_u64).filter(|n| *n > 0);
            Some((n("max_plays")?.min(1000) as usize, n("max_bytes")?.min(64 << 20) as usize))
        }),
    })
}

#[derive(Serialize, Deserialize, Clone, Default)]
pub(crate) struct Saved {
    // the replay's sha256
    id: String,
    client: String,
    name: String,
    at: i64,
    md5: String,
    replay: PathBuf,
    chart: Option<PathBuf>,
    artist: String,
    title: String,
    version: String,
    keys: Option<usize>,
    mods: String,
    rate: Option<f64>,
    accuracy: Option<f64>,
    // the map, speed and mods, hashed: only the best of each goes. 0 for a play without a replay
    #[serde(default)]
    combo: u64,
    // see replays::accuracies
    #[serde(default)]
    accuracies: [u32; 2],
    online_id: Option<i64>,
    // the map's id on osu!, none for one never submitted
    #[serde(default)]
    map_id: Option<i64>,
    // of its file, see Known. None for a play without one
    #[serde(default)]
    key: Option<u64>,
    // the files of the same replay that weren't kept, see COPY
    #[serde(default)]
    copies: Vec<u64>,
    // lazer only, stable's is read from the .osu when asked for
    #[serde(skip)]
    cover: Option<PathBuf>,
    #[serde(skip)]
    missing: Option<&'static str>,
    // what the site had against it, once refused
    #[serde(skip)]
    refused: Option<String>,
    // the osu! score it was refused for
    #[serde(skip)]
    osu_score: Option<String>,
}

// a number this long loses its end in the page
fn combo_text(combo: u64) -> String {
    format!("{combo:016x}")
}

impl Saved {
    // the map and who played it
    fn whose(&self) -> u64 {
        start_of_hash(&format!("{} {}", self.md5, self.name.to_lowercase())).max(1)
    }

    fn public(&self) -> Value {
        json!({
            "id": self.id, "client": self.client, "name": self.name, "at": self.at, "map": self.md5,
            "title": self.title, "artist": self.artist, "version": self.version, "keys": self.keys,
            "mods": self.mods, "rate": self.rate, "accuracy": self.accuracy, "missing": self.missing, "refused": self.refused,
            "combo": combo_text(self.combo), "accuracies": self.accuracies,
            "osu_score": self.osu_score,
            "cover": self.cover.is_some() || self.chart.is_some(), "map_id": self.map_id,
        })
    }
}

pub(crate) async fn cover(b: &Arc<Bridge>, id: &str) -> Option<PathBuf> {
    let (chart, cover) = {
        let s = b.st();
        let p = s.local.plays.get(id).or_else(|| s.local.job.as_ref()?.plays.iter().find(|p| p.id == id))?;
        (p.chart.clone(), p.cover.clone())
    };
    match cover {
        Some(file) => Some(file).filter(|f| f.is_file()),
        None => replays::chart_cover(b, &chart?).await,
    }
}

// who autoplay plays as
const AUTOPLAY_NAMES: [&str; 2] = ["osu!topus", "osu!"];

// None for anything that isn't a finished mania play by a person
// years 1 to 9999
const DATES: std::ops::Range<i64> = -62_135_596_800_000..253_402_300_800_000;

fn read_replay(file: &Path) -> Option<Saved> {
    let bytes = crate::read_capped_sync(file, crate::MAX_REPLAY_BYTES).ok()?;
    let header = osr::parse_osr(&bytes).ok().filter(|h| h.mode == 3 && h.complete && h.mods & AUTOMATED_MODS == 0)?;
    let name = header.player_name.unwrap_or_default();
    if AUTOPLAY_NAMES.iter().any(|n| name.eq_ignore_ascii_case(n)) {
        return None;
    }
    let replay = osr::parse_summary(&bytes).ok()?;
    let lazer = replay.lazer_file;
    let (mods, rate) = crate::analysis::replay_mods(&replay, lazer);
    // damaged, or made by something else: the site can't take one without its map or a real date
    let md5 = header.beatmap_md5.map(|m| m.to_lowercase()).filter(|m| m.len() == 32 && m.bytes().all(|c| c.is_ascii_hexdigit()))?;
    if !DATES.contains(&header.played_at) {
        return None;
    }
    let combo = start_of_hash(&format!("{md5} {}", crate::analysis::replay_combo(&replay, lazer))).max(1);
    Some(Saved {
        // lazer names its files by this, but not every one still matches its name
        id: replays::sha256_hex(&bytes),
        client: if lazer { "lazer" } else { "stable" }.into(),
        name,
        at: header.played_at,
        md5,
        replay: file.into(),
        mods,
        rate,
        accuracy: replays::replay_accuracy(&replay, lazer),
        combo,
        accuracies: replays::accuracies(&replay),
        online_id: replay.online_id,
        ..Default::default()
    })
}

// the mania plays in scores.db with no replay in Data/r. The file repeats a replay's header for each
fn without_replay(db: &[u8], replays: &HashSet<String>) -> Option<Vec<Saved>> {
    let mut r = osr::Reader { buf: db, o: 0 };
    r.i32().ok()?;
    let mut out = vec![];
    for _ in 0..r.i32().ok()? {
        r.string().ok()?;
        for _ in 0..r.i32().ok()? {
            let mode = r.u8().ok()?;
            r.i32().ok()?;
            let md5 = r.string().ok()?.unwrap_or_default().to_lowercase();
            let name = r.string().ok()?.unwrap_or_default();
            r.string().ok()?;
            let mut counts = [0; 6];
            for c in &mut counts {
                *c = u32::from(r.u16().ok()?);
            }
            r.take(4 + 2 + 1).ok()?;
            let mods = i64::from(r.i32().ok()?);
            r.string().ok()?;
            let ticks = r.i64().ok()?;
            r.take(4 + 8).ok()?;
            // target practice's accuracy
            if mods & (1 << 23) != 0 {
                r.take(8).ok()?;
            }
            let file = format!("{md5}-{}", ticks.checked_sub(FILETIME_TICKS)?);
            if mode != 3 || mods & AUTOMATED_MODS != 0 || replays.contains(&file) {
                continue;
            }
            let replay = osr::Replay { mode, lazer_file: false, mods, counts, rows: vec![], lazer: None, online_id: None };
            out.push(Saved {
                id: file,
                client: "stable".into(),
                name,
                at: ticks / 10_000 - 62_135_596_800_000,
                md5,
                mods: crate::analysis::replay_mods(&replay, false).0,
                accuracy: replays::replay_accuracy(&replay, false),
                missing: Some("replay"),
                ..Default::default()
            });
        }
    }
    Some(out)
}

// (replay, lazer's chart, lazer's background)
type ReplayFile = (PathBuf, Option<PathBuf>, Option<PathBuf>);

fn stable_replays(dir: &Path) -> (Vec<ReplayFile>, HashSet<String>) {
    let (mut files, mut names) = (vec![], HashSet::new());
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let file = e.file_name().to_string_lossy().to_lowercase();
        let Some(stem) = file.strip_suffix(".osr") else { continue };
        names.insert(stem.to_string());
        files.push((e.path(), None, None));
    }
    (files, names)
}

fn stable_without_replay(dir: &Path, names: &HashSet<String>) -> Vec<Saved> {
    let Some(db) = dir.ancestors().nth(2).map(|game| game.join("scores.db")).and_then(|f| crate::read_capped_sync(&f, 512 << 20).ok()) else {
        return vec![];
    };
    without_replay(&db, names).unwrap_or_else(|| {
        log!("local plays: couldn't read scores.db, the plays without a replay aren't listed");
        vec![]
    })
}

// md5 → (lazer's chart, its background)
type LazerMaps = HashMap<String, (PathBuf, Option<PathBuf>)>;

fn lazer_replays(files: &Path) -> Result<(Vec<ReplayFile>, LazerMaps), String> {
    let db = files.parent().ok_or("no lazer folder")?.join("client.realm");
    let realm = std::fs::read(&db).ok().and_then(crate::realm::Realm::open);
    let scores = realm.as_ref().and_then(crate::realm::scores).ok_or("couldn't read lazer's scores")?;
    let backgrounds = realm.as_ref().and_then(crate::realm::backgrounds).unwrap_or_default();
    let path = |hash: &str| {
        let hash = Some(hash).filter(|h| !h.is_empty() && h.bytes().all(|c| c.is_ascii_hexdigit()))?;
        Some(files.join(&hash[..1]).join(hash.get(..2)?).join(hash))
    };
    let cover = |chart: &str| backgrounds.get(chart).and_then(|h| path(h));
    let maps = realm.as_ref().and_then(crate::realm::maps).unwrap_or_default();
    let maps = maps.into_iter().filter_map(|(md5, chart)| Some((md5, (path(&chart)?, cover(&chart))))).collect();
    Ok((scores.into_iter().filter_map(|(replay, chart)| Some((path(&replay)?, path(&chart), cover(&chart)))).collect(), maps))
}

// disk-bound
const READERS: usize = 4;

// the first `stable` files are stable's. Each play counts for the folder it's in, as a search that skips
// the ones the site has can only tell that much; one lazer took over from stable counts as stable's
fn read_replays(b: &Arc<Bridge>, files: &[ReplayFile], stable: usize) -> Vec<Saved> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Mutex, PoisonError};
    let next = AtomicUsize::new(0);
    // id → found in stable's folder
    let seen: Mutex<HashMap<String, bool>> = Mutex::default();
    let read_some = || {
        let mut mine = vec![];
        loop {
            let at = next.fetch_add(1, Ordering::Relaxed);
            let Some((file, chart, cover)) = files.get(at) else { break };
            let Some(mut play) = read_replay(file) else { continue };
            play.chart = chart.as_ref().filter(|f| f.is_file()).cloned();
            play.cover.clone_from(cover);
            play.key = file_key(file);
            let in_stable = at < stable;
            // None: not counted again. Some(true): counted before as lazer's
            let counted = {
                let mut seen = seen.lock().unwrap_or_else(PoisonError::into_inner);
                let counted = match seen.get(&play.id) {
                    None => Some(false),
                    Some(false) if in_stable => Some(true),
                    Some(_) => None,
                };
                if counted.is_some() {
                    seen.insert(play.id.clone(), in_stable);
                }
                counted
            };
            if let Some(was_lazer) = counted {
                let mut s = b.st();
                if let Some(n) = s.local.found.get_mut("lazer").filter(|_| was_lazer) {
                    *n = n.saturating_sub(1);
                }
                *s.local.found.entry(if in_stable { "stable" } else { "lazer" }.into()).or_default() += 1;
            }
            mine.push((at, play));
        }
        mine
    };
    let mut read: Vec<(usize, Saved)> = std::thread::scope(|scope| {
        let readers: Vec<_> = (0..READERS).map(|_| scope.spawn(read_some)).collect();
        readers.into_iter().flat_map(|r| r.join().unwrap_or_default()).collect()
    });
    read.sort_unstable_by_key(|(at, _)| *at);
    let (mut kept, mut by_id): (Vec<Saved>, HashMap<String, usize>) = (vec![], HashMap::new());
    for (_, p) in read {
        match by_id.get(&p.id) {
            Some(&at) => kept[at].copies.extend(p.key),
            None => {
                by_id.insert(p.id.clone(), kept.len());
                kept.push(p);
            }
        }
    }
    kept
}

const SAME_PLAY_MS: i64 = 1000;

// lazer saves a play for stable with only the mods stable has: any DT or HT speed becomes the usual one
// and DC is gone, so the copy looks like another play, at a speed it wasn't played at. `known` are the
// lazer plays the site has. Returns the copies it took out
fn leave_out_converted(plays: &mut Vec<Saved>, known: &[(u64, i64)]) -> Vec<Saved> {
    let mut originals: HashMap<u64, Vec<(i64, Option<usize>)>> = HashMap::new();
    for (whose, at) in known {
        originals.entry(*whose).or_default().push((*at, None));
    }
    for (i, p) in plays.iter().enumerate().filter(|(_, p)| p.client == "lazer") {
        originals.entry(p.whose()).or_default().push((p.at, Some(i)));
    }
    if originals.is_empty() {
        return vec![];
    }
    // play → the lazer one it's a copy of, None when that's only known
    let of: HashMap<usize, Option<usize>> = plays
        .iter()
        .enumerate()
        .filter(|(_, p)| p.client != "lazer")
        .filter_map(|(i, p)| Some((i, originals.get(&p.whose())?.iter().find(|(at, _)| (at - p.at).abs() <= SAME_PLAY_MS)?.1)))
        .collect();
    for (copy, original) in &of {
        if let Some(original) = original {
            let files: Vec<u64> = plays[*copy].key.into_iter().chain(plays[*copy].copies.iter().copied()).collect();
            plays[*original].copies.extend(files);
        }
    }
    let (left, kept) = std::mem::take(plays).into_iter().enumerate().partition::<Vec<_>, _>(|(i, _)| of.contains_key(i));
    *plays = kept.into_iter().map(|(_, p)| p).collect();
    left.into_iter().map(|(_, p)| p).collect()
}

struct Chart {
    mania: bool,
    artist: String,
    title: String,
    version: String,
    keys: usize,
    id: Option<i64>,
}

// stable's own list of its maps has their md5s, so none of the files in Songs have to be read. None
// for one that can't be read through, like those from before 2019-11-06
fn listed_charts(db: &[u8], songs: &Path, wanted: &HashSet<String>) -> Option<HashMap<String, (PathBuf, Chart)>> {
    let mut r = osr::Reader { buf: db, o: 0 };
    if r.i32().ok()? < 20_191_106 {
        return None;
    }
    r.take(4 + 1 + 8).ok()?;
    r.raw_string().ok()?;
    let text = |s: Option<&[u8]>| String::from_utf8_lossy(s.unwrap_or_default()).into_owned();
    let mut out = HashMap::new();
    for _ in 0..r.i32().ok()? {
        let mut names = [None; 9];
        for n in &mut names {
            *n = r.raw_string().ok()?;
        }
        let [artist, artist_unicode, title, title_unicode, _, version, _, md5, file] = names;
        // status, note counts, when it was changed, AR
        r.take(1 + 6 + 8 + 4).ok()?;
        let cs = f32::from_le_bytes(r.take(4).ok()?.try_into().ok()?);
        r.take(4 + 4 + 8).ok()?;
        // star ratings by mods, for each mode
        for _ in 0..4 {
            for _ in 0..r.i32().ok()? {
                r.take(1 + 4).ok()?;
                let bytes = match r.u8().ok()? {
                    0x0c => 4,
                    0x0d => 8,
                    _ => return None,
                };
                r.take(bytes).ok()?;
            }
        }
        r.take(12).ok()?;
        let points = usize::try_from(r.i32().ok()?).ok()?;
        r.take(points.checked_mul(17)?).ok()?;
        let id = i64::from(r.i32().ok()?);
        // set and thread ids, grades, offset, stack leniency
        r.take(8 + 4 + 2 + 4).ok()?;
        let mode = r.u8().ok()?;
        r.raw_string().ok()?;
        r.raw_string().ok()?;
        r.take(2).ok()?;
        r.raw_string().ok()?;
        r.take(1 + 8 + 1).ok()?;
        let folder = r.raw_string().ok()?;
        r.take(8 + 5 + 4 + 1).ok()?;
        let Some(md5) = md5.and_then(|m| std::str::from_utf8(m).ok()).filter(|m| wanted.contains(*m)) else { continue };
        let path = songs.join(folder_on_disk(&text(folder))).join(text(file));
        if path.is_file() {
            let keys = crate::beatmap::key_count(f64::from(cs));
            let chart = Chart { mania: mode == 3, artist: either(text(artist), text(artist_unicode)), title: either(text(title), text(title_unicode)), version: text(version), keys, id: Some(id).filter(|id| *id > 0) };
            out.insert(md5.to_string(), (path, chart));
        }
    }
    Some(out)
}

// a name without a title ends in a space, which osu! keeps in its list but windows drops when the
// folder's made
fn folder_on_disk(folder: &str) -> String {
    let real = |part: &str| match part.trim_end_matches([' ', '.']) {
        "" => part.to_string(),
        kept => kept.to_string(),
    };
    folder.split('\\').map(real).collect::<Vec<_>>().join("/")
}

// a map can come with only its original title and artist
fn either(name: String, unicode: String) -> String {
    if name.is_empty() { unicode } else { name }
}

fn read_chart(file: &Path, md5: &str) -> Option<Chart> {
    let bytes = crate::read_capped_sync(file, crate::MAX_CHART_BYTES).ok().filter(|b| replays::md5_hex(b) == md5)?;
    let text = String::from_utf8_lossy(&bytes);
    let field = |name: &str| text.lines().find_map(|l| l.trim().strip_prefix(name)?.strip_prefix(':')).unwrap_or("").trim().to_string();
    Some(Chart {
        mania: crate::beatmap::made_for_mania(&text),
        artist: either(field("Artist"), field("ArtistUnicode")),
        title: either(field("Title"), field("TitleUnicode")),
        version: field("Version"),
        keys: crate::beatmap::key_count(crate::beatmap::parse_float(&field("CircleSize"))),
        id: field("BeatmapID").parse().ok().filter(|id| *id > 0),
    })
}

fn add_charts(plays: &mut [Saved], listed: HashMap<String, (PathBuf, Chart)>, songs: &HashMap<String, PathBuf>) {
    let mut read: HashMap<String, Option<(PathBuf, Chart)>> = listed.into_iter().map(|(md5, c)| (md5, Some(c))).collect();
    for play in plays.iter_mut() {
        let own = play.chart.take();
        let chart = read.entry(play.md5.clone()).or_insert_with(|| {
            own.iter().chain(songs.get(&play.md5)).find_map(|f| Some((f.clone(), read_chart(f, &play.md5)?)))
        });
        let Some((file, c)) = chart else {
            play.missing = play.missing.or(Some("map"));
            continue;
        };
        play.chart = Some(file.clone());
        (play.artist, play.title, play.version, play.keys, play.map_id) = (c.artist.clone(), c.title.clone(), c.version.clone(), c.mania.then_some(c.keys), c.id);
        // the site refuses converts
        if !c.mania {
            play.missing = Some("convert");
        }
    }
}

// a map that's only in lazer, for a play that has none
fn borrow_charts(plays: &mut [Saved], maps: &LazerMaps) {
    for p in plays.iter_mut().filter(|p| p.chart.is_none()) {
        if let Some((file, cover)) = maps.get(&p.md5).filter(|(file, _)| file.is_file()) {
            p.chart = Some(file.clone());
            p.cover.clone_from(cover);
        }
    }
}

// practice maps and cuts keep their plays here, as when they're played
fn leave_out_made(plays: &mut [Saved], made: &HashMap<String, Option<(String, String)>>) {
    for p in plays {
        let known = made.get(&p.md5);
        if known.is_none() && !crate::practice::marked(&p.version) {
            continue;
        }
        p.missing = Some("practice");
        if let Some(Some((title, version))) = known.filter(|_| p.title.is_empty()) {
            (p.title, p.version) = (title.clone(), version.clone());
        }
    }
}

// a window closed while it looks takes the request down with it, at any point
struct Scanning<'a>(&'a Arc<Bridge>);

impl Drop for Scanning<'_> {
    fn drop(&mut self) {
        let mut s = self.0.st();
        (s.local.scanning, s.local.doing, s.local.checked) = (false, None, (0, 0));
    }
}

pub(crate) async fn scan(b: &Arc<Bridge>) -> Result<Value, String> {
    let _scanning = loop {
        {
            let mut s = b.st();
            if s.local.busy() {
                return Err("they're being sent".into());
            }
            if !s.local.scanning {
                s.local.scanning = true;
                s.local.doing = Some("files");
                s.local.found.clear();
                s.local.unread = false;
                break Scanning(b);
            }
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    let account = binding(&b.st()).ok_or("not connected")?;
    load_known(b, &account).await;
    let (mut plays, known) = find(b).await?;
    ask_site(b, &mut plays).await?;
    {
        let mut s = b.st();
        for p in plays.iter().filter(|p| matches!(p.missing, Some("tracked" | "deleted"))) {
            add_known(&mut s.local, &account, p);
        }
    }
    save_known(b).await;
    let list: Vec<Value> = plays.iter().map(Saved::public).collect();
    let mut s = b.st();
    let site_best = best_known(s.local.known.as_ref(), &plays);
    s.local.plays = plays.into_iter().map(|p| (p.id.clone(), p)).collect();
    s.local.scans += 1;
    let (b2, scan) = (b.clone(), s.local.scans);
    b.spawn(async move { forget_found(&b2, scan).await });
    Ok(json!({ "plays": list, "found": s.local.found, "unread": s.local.unread, "known": known, "site_best": site_best }))
}

// the best accuracies the site has, or had, of the maps, speeds and mods that have plays to send
fn best_known(known: Option<&Known>, plays: &[Saved]) -> BTreeMap<String, [u32; 2]> {
    let open: HashSet<u64> = plays.iter().filter(|p| p.missing.is_none()).map(|p| p.combo).collect();
    let mut best = BTreeMap::new();
    for KnownPlay { combo, accuracies: [stable, v2], .. } in known.into_iter().flat_map(|k| k.keys.values()).filter(|p| open.contains(&p.combo)) {
        let b = best.entry(combo_text(*combo)).or_insert([0; 2]);
        *b = [b[0].max(*stable), b[1].max(*v2)];
    }
    best
}

// nobody can pick from them once the window is closed
async fn forget_found(b: &Arc<Bridge>, scan: u64) {
    let mut alone = 0;
    while alone < 2 {
        tokio::time::sleep(Duration::from_secs(30)).await;
        alone = if b.events.receiver_count() == 0 { alone + 1 } else { 0 };
        if b.st().local.scans != scan {
            return;
        }
    }
    b.st().local.plays = HashMap::new();
}

// lazer's files, where its database is there too: an old install can leave the folder behind
fn lazer_files(b: &Arc<Bridge>) -> Option<PathBuf> {
    let files = b.st().reader.lazer_files_dir.clone();
    (files.is_dir() && files.parent()?.join("client.realm").is_file()).then_some(files)
}

// where each game is, before anything of theirs is read
pub(crate) fn games(b: &Arc<Bridge>) -> Value {
    let stable = Some(b.replay_dir()).filter(|d| d.is_dir()).and_then(|d| d.ancestors().nth(2).map(Path::to_path_buf));
    let lazer = lazer_files(b).and_then(|f| f.parent().map(Path::to_path_buf));
    let games: BTreeMap<&str, String> = [("stable", stable), ("lazer", lazer)].into_iter().filter_map(|(g, dir)| Some((g, dir?.display().to_string()))).collect();
    json!(games)
}

// how long a batch is asked again for before the look gives up: the site is gone for a while when it's
// updated, and a look through thousands of plays shouldn't have to start over for that
const KEEP_ASKING: Duration = Duration::from_secs(120);
const ASK_AGAIN: Duration = Duration::from_secs(if cfg!(test) { 0 } else { 2 });
const ASK_AGAIN_MAX: Duration = Duration::from_secs(10);

#[derive(Debug, PartialEq)]
enum Unchecked {
    // these plays, not the search
    Refused(String),
    Failed(String),
}

// one play costs about ten, halving 1000 down to it
const REFUSALS: u32 = 100;

async fn check(b: &Arc<Bridge>, asked: &Value) -> Result<Value, Unchecked> {
    let started = tokio::time::Instant::now();
    let mut unanswered = ASK_AGAIN;
    loop {
        let (why, wait) = match api(b, "/local-imports/check", Req::json(reqwest::Method::POST, asked)).await {
            Ok(res) if res.ok() => return Ok(res.json()),
            Ok(res) => {
                let why = format!("the check answered {}", res.status);
                if [400, 413, 422].contains(&res.status) {
                    return Err(Unchecked::Refused(why));
                }
                if res.status != 429 && res.status < 500 {
                    return Err(Unchecked::Failed(why));
                }
                let wait = res.header("retry-after").and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(5).clamp(1, 60);
                (why, Duration::from_secs(wait))
            }
            // offline is the token's renewal not getting through
            Err(Fail::Other(why) | Fail::Conn("offline", why)) => {
                let wait = unanswered;
                unanswered = (unanswered * 2).min(ASK_AGAIN_MAX);
                (why, wait)
            }
            Err(e) => return Err(Unchecked::Failed(e.message().to_string())),
        };
        if started.elapsed() + wait > KEEP_ASKING {
            return Err(Unchecked::Failed(why));
        }
        log!("local plays: {why}, asking again in {}s", wait.as_secs());
        tokio::time::sleep(wait).await;
    }
}

fn checked(p: &mut Saved, a: &Value) {
    match a.get("status").and_then(Value::as_str) {
        Some("tracked") => p.missing = Some("tracked"),
        Some("deleted") => p.missing = Some("deleted"),
        Some("rejected") if a.pointer("/error/code").and_then(Value::as_str) == Some("not_mania") => p.missing = Some("convert"),
        Some("rejected") => {
            p.missing = Some("refused");
            p.refused = a.pointer("/error/message").and_then(Value::as_str).map(String::from);
            p.osu_score = osu_score(a);
        }
        _ if p.missing == Some("map") && a.get("chart_known") == Some(&Value::Bool(true)) => p.missing = None,
        _ => {}
    }
}

// the score on osu! that has the play already, when the site names one. It ends up in a link
fn osu_score(answer: &Value) -> Option<String> {
    let id = answer.pointer("/error/osu_score_id").and_then(Value::as_str)?;
    (!id.is_empty() && id.len() <= 20 && id.bytes().all(|c| c.is_ascii_digit())).then(|| id.into())
}

// which ones the site has, or had until the player deleted them, and the maps it has that aren't here
async fn ask_site(b: &Arc<Bridge>, plays: &mut [Saved]) -> Result<(), String> {
    let said = |f: Fail| f.message().to_string();
    let caps = auth::caps(b).await.map_err(said)?;
    let limits = limits(Some(&caps)).ok_or("the site doesn't take them")?;
    let mut open: Vec<&mut Saved> = plays.iter_mut().filter(|p| matches!(p.missing, None | Some("map"))).collect();
    let started = std::time::Instant::now();
    {
        let mut s = b.st();
        (s.local.doing, s.local.checked) = (Some("site"), (0, open.len()));
    }
    let mut next_at = tokio::time::Instant::now();
    let mut refusals = 0;
    let mut left: VecDeque<&mut [&mut Saved]> = open.chunks_mut(limits.check_items).collect();
    while let Some(batch) = left.pop_front() {
        let asked: Vec<Value> = batch
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let mut q = json!({ "id": i.to_string(), "replay_sha256": p.id, "chart_md5": p.md5, "played_at": crate::iso_from_ms(p.at) });
                if let Some(id) = p.online_id {
                    q["online_score_id"] = id.to_string().into();
                }
                q
            })
            .collect();
        tokio::time::sleep_until(next_at).await;
        next_at = tokio::time::Instant::now() + Duration::from_millis(limits.check_every_ms);
        let answer = match check(b, &json!({ "plays": asked })).await {
            Ok(answer) => answer,
            // one the site can't make sense of has all of them refused: halved until it's by itself
            Err(Unchecked::Refused(why)) if refusals < REFUSALS => {
                refusals += 1;
                if batch.len() > 1 {
                    let (first, rest) = batch.split_at_mut(batch.len() / 2);
                    left.push_front(rest);
                    left.push_front(first);
                } else if let Some(p) = batch.first_mut() {
                    log!("local plays: {why} for {}, left out", p.replay.display());
                    p.missing = Some("refused");
                    b.st().local.checked.0 += 1;
                }
                continue;
            }
            Err(Unchecked::Refused(why) | Unchecked::Failed(why)) => return Err(why),
        };
        b.st().local.checked.0 += batch.len();
        for a in answer.get("plays").and_then(Value::as_array).into_iter().flatten() {
            let at = a.get("id").and_then(Value::as_str).and_then(|i| i.parse::<usize>().ok());
            let Some(p) = at.and_then(|i| batch.get_mut(i)) else { continue };
            checked(p, a);
        }
    }
    log!("local plays: {} checked with the site in {:.1}s", open.len(), started.elapsed().as_secs_f64());
    Ok(())
}

// the plays, and how many the site already has that weren't read again
async fn find(b: &Arc<Bridge>) -> Result<(Vec<Saved>, usize), String> {
    let (replay_dir, lazer_files) = (b.replay_dir(), lazer_files(b));
    let (db, songs) = (replay_dir.ancestors().nth(2).map(|game| game.join("osu!.db")), b.songs_dir());
    let (known, known_lazer): (HashSet<u64>, Vec<(u64, i64)>) = {
        let s = b.st();
        let keys = s.local.known.as_ref().map(|k| &k.keys);
        (keys.into_iter().flat_map(|k| k.keys().copied()).collect(), keys.into_iter().flat_map(|k| k.values()).filter(|p| p.original != 0).map(|p| (p.original, p.at)).collect())
    };
    let started = std::time::Instant::now();
    let b2 = b.clone();
    let (mut plays, skipped, lazer_maps) = tokio::task::spawn_blocking(move || {
        let (mut files, mut names, mut lazer_maps) = (vec![], HashSet::new(), LazerMaps::new());
        if replay_dir.is_dir() {
            b2.st().local.found.insert("stable".into(), 0);
            (files, names) = stable_replays(&replay_dir);
        }
        let stable = files.len();
        if let Some(dir) = lazer_files {
            match lazer_replays(&dir) {
                Ok((more, maps)) => {
                    lazer_maps = maps;
                    b2.st().local.found.entry("lazer".into()).or_default();
                    files.extend(more);
                }
                Err(e) if replay_dir.is_dir() => {
                    log!("local plays: {e}, only stable's are listed");
                    b2.st().local.unread = true;
                }
                Err(e) => return Err(e),
            }
        }
        // [stable's, lazer's]
        let mut skipped = [0; 2];
        let (mut at, mut stable_left) = (0, 0);
        files.retain(|(file, _, _)| {
            let lazer = usize::from(at >= stable);
            at += 1;
            let Some(k) = file_key(file) else { return true };
            let copy = known.contains(&(k | COPY));
            let has = copy || known.contains(&k);
            skipped[lazer] += usize::from(has && !copy);
            stable_left += usize::from(!has && lazer == 0);
            !has
        });
        {
            let mut s = b2.st();
            for (client, n) in ["stable", "lazer"].into_iter().zip(skipped).filter(|(_, n)| *n > 0) {
                *s.local.found.entry(client.into()).or_default() += n;
            }
        }
        let mut plays = read_replays(&b2, &files, stable_left);
        if replay_dir.is_dir() {
            let mut ids: HashSet<String> = plays.iter().map(|p| p.id.clone()).collect();
            let more: Vec<Saved> = stable_without_replay(&replay_dir, &names).into_iter().filter(|p| ids.insert(p.id.clone())).collect();
            *b2.st().local.found.entry("stable".into()).or_default() += more.len();
            plays.extend(more);
        }
        let converted = leave_out_converted(&mut plays, &known_lazer);
        if !converted.is_empty() {
            log!("local plays: {} left out, stable's copies of lazer plays", converted.len());
            let mut s = b2.st();
            for p in &converted {
                let client = if p.missing.is_some() || p.replay.starts_with(&replay_dir) { "stable" } else { "lazer" };
                if let Some(n) = s.local.found.get_mut(client) {
                    *n = n.saturating_sub(1);
                }
            }
        }
        b2.st().local.doing = Some("maps");
        Ok::<_, String>((plays, skipped[0] + skipped[1], lazer_maps))
    })
    .await
    .map_err(|e| e.to_string())??;
    let mut wanted: HashSet<String> = plays.iter().filter(|p| p.chart.is_none()).map(|p| p.md5.clone()).collect();
    let (listed, wanted, since) = tokio::task::spawn_blocking(move || {
        let saved = db.as_ref().filter(|_| !wanted.is_empty()).and_then(|f| std::fs::metadata(f).and_then(|m| m.modified()).ok());
        let listed = saved.and(db).and_then(|f| crate::read_capped_sync(&f, 1 << 30).ok()).and_then(|db| listed_charts(&db, &songs, &wanted));
        let since = saved.filter(|_| listed.is_some());
        let listed = listed.unwrap_or_default();
        wanted.retain(|md5| !listed.contains_key(md5));
        (listed, wanted, since)
    })
    .await
    .map_err(|e| e.to_string())?;
    // osu! writes its list when it closes, the maps added since are only in Songs
    let songs = replays::find_charts(b, wanted, since).await;
    for p in plays.iter_mut().filter(|p| p.chart.is_none()) {
        p.chart = listed.get(&p.md5).map(|(file, _)| file).or_else(|| songs.get(&p.md5)).cloned();
    }
    let b3 = b.clone();
    let plays = tokio::task::spawn_blocking(move || {
        borrow_charts(&mut plays, &lazer_maps);
        add_charts(&mut plays, listed, &songs);
        leave_out_made(&mut plays, &crate::practice::made_here(&b3));
        plays
    })
    .await
    .map_err(|e| e.to_string())?;
    log!(
        "local plays: {} found in {:.1}s, {} the site has skipped, {} without their map, {} without a replay",
        plays.len() + skipped,
        started.elapsed().as_secs_f64(),
        skipped,
        plays.iter().filter(|p| p.missing == Some("map")).count(),
        plays.iter().filter(|p| p.missing == Some("replay")).count()
    );
    Ok((plays, skipped))
}

pub(crate) fn status(b: &Arc<Bridge>, since: usize, plays: bool) -> Value {
    let s = b.st();
    let job = s.local.job.as_ref().map(|j| {
        json!({
            "total": j.plays.len(),
            // the site has the files of these, it's done with the ones that have a result
            "uploaded": j.sent.len() + j.held.len() + j.results.len(),
            "results": j.results.get(since..).unwrap_or_default(),
            "paused": j.paused,
            "stopped": j.stopped,
            "over": j.over,
            "plays": plays.then(|| j.plays.iter().map(Saved::public).collect::<Vec<_>>()),
        })
    });
    let checked = (s.local.doing == Some("site")).then_some([s.local.checked.0, s.local.checked.1]);
    json!({ "scanning": s.local.scanning, "doing": s.local.doing, "checked": checked, "found": s.local.found, "job": job })
}

// the job whole, once, as with many plays it's tens of MB
const FILE: &str = "local-plays.json";
// what happened since, a line each: the job's id, then its steps
const STEPS: &str = "local-plays.log";

pub(crate) async fn save(b: &Arc<Bridge>) {
    static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _turn = TURN.lock().await;
    let (file, log) = (b.env.data_dir.join(FILE), b.env.data_dir.join(STEPS));
    enum Keep {
        Nothing,
        Whole(u64, String, Vec<u8>),
        More(u64, Vec<Step>),
    }
    let keep = match &mut b.st().local.job {
        None => Keep::Nothing,
        Some(j) if j.kept => Keep::More(j.number, std::mem::take(&mut j.steps)),
        Some(j) => {
            j.id = uuid::Uuid::new_v4().to_string();
            j.steps.clear();
            j.kept = true;
            Keep::Whole(j.number, j.id.clone(), serde_json::to_vec(j).unwrap_or_default())
        }
    };
    let lines = |steps: &[Step]| steps.iter().filter_map(|x| serde_json::to_string(x).ok()).fold(String::new(), |out, x| out + &x + "\n");
    let (number, written) = match keep {
        Keep::Nothing => {
            let _ = tokio::fs::remove_file(&file).await;
            let _ = tokio::fs::remove_file(&log).await;
            (0, Ok(()))
        }
        Keep::Whole(number, id, bytes) => (number, match crate::write_file(&file, &bytes).await {
            Ok(()) => crate::write_file(&log, format!("{id}\n").as_bytes()).await,
            Err(e) => Err(e),
        }),
        Keep::More(_, steps) if steps.is_empty() => (0, Ok(())),
        Keep::More(number, steps) => (number, add_to(&log, &lines(&steps)).await),
    };
    if let Err(e) = written {
        log!("local plays: save failed: {e}");
        // whole again next time
        if let Some(j) = b.st().local.job.as_mut().filter(|j| j.number == number) {
            j.kept = false;
        }
    }
    save_known(b).await;
}

async fn add_to(file: &Path, text: &str) -> std::io::Result<()> {
    use tokio::io::AsyncWriteExt;
    let mut f = tokio::fs::OpenOptions::new().append(true).open(file).await?;
    f.write_all(text.as_bytes()).await?;
    f.flush().await
}

async fn read_job(b: &Arc<Bridge>) -> Option<Job> {
    let bytes = tokio::fs::read(b.env.data_dir.join(FILE)).await.ok()?;
    let mut job: Job = match serde_json::from_slice(&bytes) {
        Ok(job) => job,
        Err(e) => {
            log!("local plays: can't read what was being sent ({e})");
            return None;
        }
    };
    let text = tokio::fs::read_to_string(b.env.data_dir.join(STEPS)).await.unwrap_or_default();
    let mut lines = text.lines();
    if !job.id.is_empty() && lines.next() == Some(job.id.as_str()) {
        // up to one cut short by a crash
        job.replay(lines.map_while(|l| serde_json::from_str(l).ok()).collect());
    }
    Some(job)
}

// only plays the last scan found and had nothing against
pub(crate) fn send(b: &Arc<Bridge>, ids: Vec<String>) -> bool {
    let mut s = b.st();
    if s.local.busy() || s.local.scanning || limits(s.caps.as_ref()).is_none() {
        return false;
    }
    let Some(account) = binding(&s) else { return false };
    let mut seen = HashSet::new();
    let plays: Vec<Saved> =
        ids.iter().filter(|id| seen.insert(*id)).filter_map(|id| s.local.plays.get(id)).filter(|p| p.missing.is_none()).cloned().collect();
    if plays.is_empty() {
        return false;
    }
    log!("local plays: sending {}", plays.len());
    let job = Job {
        number: 0,
        id: String::new(),
        account,
        plays,
        sent: vec![],
        held: vec![],
        results: vec![],
        blobs: vec![],
        paused: false,
        stopped: false,
        over: false,
        wait_until: 0,
        kept: false,
        steps: vec![],
    };
    // the job has its own
    s.local.plays = HashMap::new();
    start(b, &mut s.local, job);
    true
}

fn start(b: &Arc<Bridge>, local: &mut Local, mut job: Job) {
    local.jobs += 1;
    let number = local.jobs;
    job.number = number;
    local.job = Some(job);
    let b = b.clone();
    b.clone().spawn(async move { run(&b, number).await });
}

// goes on with what was being sent when it closed
pub(crate) async fn resume(b: &Arc<Bridge>) {
    let Some(job) = read_job(b).await else { return };
    log!("local plays: going on, {} of {} sent, {} with a result", job.sent.len() + job.held.len() + job.results.len(), job.plays.len(), job.results.len());
    load_known(b, &job.account).await;
    start(b, &mut b.st().local, job);
}

pub(crate) fn steer(b: &Arc<Bridge>, what: &str) -> bool {
    {
        let mut s = b.st();
        // its end was shown
        if what == "seen" {
            s.local.job.take_if(|j| j.over);
        } else {
            let Some(j) = s.local.job.as_mut().filter(|j| !j.over) else { return false };
            match what {
                "pause" => j.take(Step::Paused(true)),
                "resume" => j.take(Step::Paused(false)),
                "stop" => j.take(Step::Stopped),
                _ => return false,
            }
            log!("local plays: {what}");
        }
    }
    let b2 = b.clone();
    b.spawn(async move { save(&b2).await });
    true
}

fn binding(s: &crate::State) -> Option<Binding> {
    let c = s.config.connection.as_ref()?;
    Some(Binding { issuer: c.issuer.clone(), environment: c.environment.clone(), user_id: c.user_id.clone(), installation_id: c.installation_id.clone() })
}

enum Turn {
    Gone,
    Wait,
    // only for the results of those already there
    Ask,
    Send,
}

fn turn(b: &Arc<Bridge>, number: u64) -> Turn {
    let s = b.st();
    let Some(j) = s.local.job.as_ref().filter(|j| j.number == number) else { return Turn::Gone };
    let Some(now) = binding(&s) else { return Turn::Wait };
    // connected as someone else, these aren't theirs
    if now.user_id != j.account.user_id || now.environment != j.account.environment || now.issuer != j.account.issuer {
        return Turn::Gone;
    }
    let now = now_ms();
    if s.connection.status != "connected" || now < j.wait_until || limits(s.caps.as_ref()).is_none() {
        return Turn::Wait;
    }
    // the plays finished just now go first
    let new = !s.sends_no_plays() && s.queue.items.iter().any(|i| i.phase == "send" && !i.on_hold && i.next_attempt_at <= now);
    if j.paused || j.stopped || new {
        Turn::Ask
    } else {
        Turn::Send
    }
}

// connected again since: the site refuses what was still waiting under the old connection, unless the new
// one offers it too. Those with a result stay
fn moved(b: &Arc<Bridge>, number: u64, left: &mut VecDeque<String>) -> Option<Binding> {
    let mut s = b.st();
    let now = binding(&s).filter(|now| s.connection.status == "connected" && !now.installation_id.is_null())?;
    let j = s.local.job.as_mut().filter(|j| j.number == number && j.account.installation_id != now.installation_id)?;
    let waiting: Vec<String> = j.sent.iter().map(|(id, _)| id.clone()).collect();
    if !waiting.is_empty() {
        log!("local plays: a new connection, {} offered again", waiting.len());
    }
    j.sent.clear();
    for id in waiting.into_iter().rev() {
        left.push_front(id);
    }
    j.account = now.clone();
    // the account is only in the whole one
    j.kept = false;
    Some(now)
}

// taken before the file is written, so another play letting go of the same map leaves it there
fn take_blob(b: &Arc<Bridge>, mine: &mut Vec<String>, bytes: &[u8]) {
    let sha = replays::sha256_hex(bytes);
    if let Some(j) = &mut b.st().local.job {
        j.blobs.push(sha.clone());
    }
    mine.push(sha);
}

// removes the copies nothing else needs. the lock stays held for it, see take_blob
fn drop_blobs(b: &Arc<Bridge>, mine: Vec<String>) {
    let mut s = b.st();
    for sha in mine {
        let Some(j) = &mut s.local.job else { return };
        if let Some(at) = j.blobs.iter().position(|x| *x == sha) {
            j.blobs.swap_remove(at);
        }
        let used = j.blobs.contains(&sha) || s.queue.items.iter().flat_map(|i| [&i.replay, &i.chart]).flatten().any(|x| x.sha256 == sha);
        if !used {
            let _ = std::fs::remove_file(b.env.blob_dir.join(sha));
        }
    }
}

async fn prepare(b: &Arc<Bridge>, p: &Saved, item: &mut Item, mine: &mut Vec<String>) -> Result<(), String> {
    let bytes = crate::read_capped(&p.replay, crate::MAX_REPLAY_BYTES).await.map_err(|e| e.to_string())?;
    if replays::sha256_hex(&bytes) != p.id {
        return Err("The replay changed since it was found.".into());
    }
    take_blob(b, mine, &bytes);
    let mut replay = replays::keep_blob(b, &bytes).await?;
    replay.played_at = Some(crate::iso_from_ms(p.at));
    item.replay = Some(replay);
    if let Some(file) = &p.chart {
        let bytes = crate::read_capped(file, crate::MAX_CHART_BYTES).await.map_err(|e| e.to_string())?;
        if replays::md5_hex(&bytes) != p.md5 {
            return Err("The map changed since it was found.".into());
        }
        take_blob(b, mine, &bytes);
        let mut chart = replays::keep_blob(b, &bytes).await?;
        chart.md5 = Some(p.md5.clone());
        item.chart = Some(chart);
    }
    Ok(())
}

fn item_of(b: &Arc<Bridge>, p: &Saved) -> Item {
    Item {
        // the site knows a play it was already sent by this
        id: format!("local:{}", p.id),
        session_id: b.session_id.clone(),
        captured_at: crate::iso_from_ms(p.at),
        detected_at_ms: p.at,
        binding: None,
        play: Play {
            client: Some(p.client.clone()),
            beatmap_md5: p.md5.clone(),
            artist: p.artist.clone().into(),
            title: p.title.clone().into(),
            version: p.version.clone().into(),
            mods: p.mods.clone(),
            rate: p.rate,
            ..Default::default()
        },
        phase: "send".into(),
        local: true,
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
        practice: false,
        kept: false,
        live: None,
    }
}

type End = (&'static str, Option<String>);

// None while it's still on its way
fn result(item: &Item) -> Option<End> {
    if ["send", "poll"].contains(&item.phase.as_str()) {
        return None;
    }
    let field = |k: &str| item.receipt.as_ref().filter(|_| item.phase == "done").and_then(|r| r.get(k)).and_then(Value::as_str);
    let (code, message) = item.error.as_ref().map_or(("", None), |e| (e.code.as_str(), e.message.clone()));
    Some(end(field("state"), field("review"), code, message, item.receipt.as_ref().and_then(osu_score)))
}

fn end(state: Option<&str>, review: Option<&str>, code: &str, message: Option<String>, osu_score: Option<String>) -> End {
    match code {
        _ if state == Some("accepted") && review == Some("held") => ("review", None),
        _ if state == Some("accepted") => ("sent", None),
        "duplicate_play" => ("already", None),
        "replay_on_another_account" => ("taken", osu_score),
        _ => ("failed", message),
    }
}

const UPLOADS: usize = 4;
const GIVE_UP_TRIES: u32 = 40;
const TROUBLE_WAIT_MS: i64 = 30_000;
const SAVE_EVERY_MS: i64 = 5000;
const ASK_EVERY_MS: i64 = if cfg!(test) { 20 } else { 1000 };
// a site that's asked one by one goes through them in order: past a few without a result, none after
// them has one either
const ASK_PAST: usize = 3;
// calls in a row for the results of many at once
const ASK_PAGES: i64 = 10;
const ASK_AGAIN_MS: i64 = if cfg!(test) { 100 } else { 10_000 };

async fn take_step(b: &Arc<Bridge>, item: &mut Item) {
    match queue::step(b, item).await {
        Ok(()) => {}
        Err(Fail::Conn(status, message)) => auth::set_connection(b, status, Some(message)),
        Err(Fail::Other(message)) if item.attempts < GIVE_UP_TRIES => {
            let offline = message.starts_with("Network error");
            queue::retry_later(item, &message, Some(TROUBLE_WAIT_MS));
            // being offline for long isn't the play's fault
            item.attempts -= u32::from(offline);
            b.st().local.wait(TROUBLE_WAIT_MS);
        }
        Err(Fail::Other(message)) => {
            item.phase = "failed".into();
            item.error = crate::types::ItemError::new("gave_up", message);
        }
    }
}

// asks about several at once: what's over with its result, and the ones to send again
async fn ask_all(b: &Arc<Bridge>, sent: &[(String, String)]) -> Option<(Vec<(String, End)>, Vec<String>)> {
    let ids: Vec<&String> = sent.iter().map(|(_, submission)| submission).collect();
    let res = match api(b, "/local-imports/status", Req::json(reqwest::Method::POST, &json!({ "submission_ids": ids }))).await {
        Ok(res) => res,
        Err(Fail::Conn(status, message)) => {
            auth::set_connection(b, status, Some(message));
            return None;
        }
        Err(Fail::Other(message)) => {
            log!("local plays: {message}, asking for the results later");
            return None;
        }
    };
    if !res.ok() {
        log!("local plays: asking for the results answered {}", res.status);
        if let Some(wait) = res.header("retry-after").and_then(|v| v.trim().parse::<i64>().ok()) {
            b.st().local.wait(wait.clamp(1, 3600) * 1000);
        }
        return None;
    }
    let (mut over, mut again) = (vec![], vec![]);
    for r in res.json().get("submissions").and_then(Value::as_array).into_iter().flatten() {
        let text = |at: &str| r.pointer(at).and_then(Value::as_str);
        let Some((id, _)) = sent.iter().find(|(_, submission)| Some(submission.as_str()) == text("/submission_id")) else { continue };
        match text("/state") {
            Some("awaiting_assets") => again.push(id.clone()),
            // refused for the connection it came from, not for the play
            Some("rejected") if text("/error/code") == Some("installation_revoked") => again.push(id.clone()),
            state @ Some("accepted" | "rejected" | "expired" | "deleted" | "gone") => {
                over.push((id.clone(), end(state, text("/review"), text("/error/code").unwrap_or(""), text("/error/message").map(String::from), osu_score(r))));
            }
            _ => {}
        }
    }
    Some((over, again))
}

// the site lost its files, or its connection ended
fn send_again(b: &Arc<Bridge>, left: &mut VecDeque<String>, id: String) {
    if let Some(j) = &mut b.st().local.job {
        j.take(Step::Again(id.clone()));
    }
    left.push_front(id);
}

enum Uploaded {
    Sent(String),
    Over(End),
    Gone,
    // didn't go with the others: by itself, and when there's room again
    Alone,
    Later,
}

async fn upload(b: &Arc<Bridge>, number: u64, p: &Saved) -> Uploaded {
    let mut mine = vec![];
    let mut item = item_of(b, p);
    let end = match prepare(b, p, &mut item, &mut mine).await {
        Ok(()) => loop {
            match turn(b, number) {
                Turn::Gone => break Uploaded::Gone,
                Turn::Send if item.next_attempt_at <= now_ms() => {}
                _ => {
                    tokio::time::sleep(Duration::from_millis(250)).await;
                    continue;
                }
            }
            take_step(b, &mut item).await;
            if item.phase == "poll" {
                break Uploaded::Sent(item.submission_id.clone().unwrap_or_default());
            }
            if let Some(end) = result(&item) {
                break Uploaded::Over(end);
            }
        },
        Err(e) => {
            log!("{}: {e}", p.title);
            Uploaded::Over(("failed", Some(e)))
        }
    };
    drop_blobs(b, mine);
    end
}

fn hold(b: &Arc<Bridge>, id: &str) {
    if let Some(j) = &mut b.st().local.job {
        j.take(Step::Held(id.into()));
    }
}

fn finish(b: &Arc<Bridge>, number: u64, p: &Saved, (result, message): End) {
    let mut s = b.st();
    if result == "sent" {
        s.boards.forget(&p.md5);
    }
    let Some(j) = s.local.job.as_mut().filter(|j| j.number == number) else { return };
    j.take(Step::Over(p.id.clone(), result.into(), message));
    // now on the site, counted or not
    if matches!(result, "sent" | "already" | "review") {
        let account = j.account.clone();
        add_known(&mut s.local, &account, p);
    }
}

async fn run(b: &Arc<Bridge>, number: u64) {
    let (plays, mut left): (HashMap<String, Saved>, VecDeque<String>) = {
        let s = b.st();
        let Some(j) = s.local.job.as_ref().filter(|j| j.number == number) else { return };
        let gone: HashSet<&String> = j.sent.iter().chain(&j.held).map(|(id, _)| id).chain(j.results.iter().map(|(id, ..)| id)).collect();
        (j.plays.iter().map(|p| (p.id.clone(), p.clone())).collect(), j.plays.iter().map(|p| p.id.clone()).filter(|id| !gone.contains(id)).collect())
    };
    // the ones that don't go with others, all of them where the site takes them one by one
    let mut alone: VecDeque<String> = VecDeque::new();
    let mut uploads: JoinSet<Vec<(String, Uploaded)>> = JoinSet::new();
    // the plays each upload carries
    let mut carried: HashMap<tokio::task::Id, Vec<String>> = HashMap::new();
    // how many go in the next bundle
    let mut together = bundle::FIRST;
    let (mut next_start, mut next_ask, mut ask_at) = (0, 0, 0);
    let mut asked_pages = 0;
    let mut ask_held = None;
    let (mut saved, mut saved_at) = (None, 0);
    loop {
        let turn = turn(b, number);
        if matches!(turn, Turn::Gone) {
            break;
        }
        if let Some(account) = moved(b, number, &mut left) {
            load_known(b, &account).await;
            (next_ask, ask_at, asked_pages) = (0, 0, 0);
            // also with none waiting, the account changed
            saved = None;
        }
        let (limits, waiting, held, stopped, done) = {
            let s = b.st();
            let Some(j) = &s.local.job else { break };
            (limits(s.caps.as_ref()), j.sent.len(), j.held.len(), j.stopped, j.results.len())
        };
        let now = now_ms();
        if saved != Some((waiting, held, done)) && now - saved_at >= SAVE_EVERY_MS {
            (saved, saved_at) = (Some((waiting, held, done)), now);
            save(b).await;
        }
        if stopped && !(left.is_empty() && alone.is_empty() && uploads.is_empty()) {
            left.clear();
            alone.clear();
            uploads.shutdown().await;
            carried.clear();
            let blobs = b.st().local.job.as_ref().map(|j| j.blobs.clone()).unwrap_or_default();
            drop_blobs(b, blobs);
        }
        if left.is_empty() && alone.is_empty() && uploads.is_empty() && waiting == 0 {
            if held == 0 {
                break;
            }
            let status = limits.as_ref().and_then(|l| l.status);
            let at = *ask_held.get_or_insert(now + status.map_or(0, |(_, every)| every));
            if now >= at && !matches!(turn, Turn::Wait) {
                let mut ids = b.st().local.job.as_ref().map(|j| j.held.clone()).unwrap_or_default();
                let mut over = vec![];
                if let Some((max, every)) = status {
                    ids.truncate(max);
                    let Some((ends, _)) = ask_all(b, &ids).await else {
                        ask_held = Some(now_ms() + every);
                        continue;
                    };
                    over = ends;
                }
                for (id, _) in ids {
                    let end = over.iter().position(|(x, _)| *x == id).map_or(("review", None), |at| over.swap_remove(at).1);
                    if let Some(p) = plays.get(&id) {
                        finish(b, number, p, end);
                    }
                }
                continue;
            }
        }
        if let (Turn::Send, Some(l)) = (&turn, &limits) {
            let going: usize = carried.values().map(Vec::len).sum();
            let room = l.in_flight.saturating_sub(going + waiting);
            // a network that stops a connection after its first few KB can't carry a bundle
            let bundle = l.bundle.filter(|_| !b.st().stalled);
            if bundle.is_none() {
                alone.append(&mut left);
            }
            if now >= next_start && uploads.len() < UPLOADS && room > 0 {
                if let Some(id) = alone.pop_front() {
                    next_start = now + l.every_ms;
                    let (b2, p, ids) = (b.clone(), plays[&id].clone(), vec![id.clone()]);
                    let task = uploads.spawn(async move { vec![(id, upload(&b2, number, &p).await)] });
                    carried.insert(task.id(), ids);
                    continue;
                }
            }
            if let Some((most, max_bytes)) = bundle.filter(|_| alone.is_empty() && uploads.len() < bundle::BUNDLES) {
                let some: Vec<Saved> = left.drain(..together.min(most).min(room).min(left.len())).map(|id| plays[&id].clone()).collect();
                if !some.is_empty() {
                    let (b2, ids) = (b.clone(), some.iter().map(|p| p.id.clone()).collect());
                    let task = uploads.spawn(async move { bundle::send(&b2, number, some, max_bytes).await });
                    carried.insert(task.id(), ids);
                    continue;
                }
            }
        }
        if !matches!(turn, Turn::Wait) && waiting > 0 && now >= next_ask {
            if let Some((l, (max, every))) = limits.as_ref().and_then(|l| Some((l, l.status?))) {
                // they don't get their results in the order they went, so all of them are asked about, a few
                // pages at a time: the calls count toward the same limit as a search's, half of it at most
                let pages = (every / l.check_every_ms.max(1) as i64 / 2).clamp(1, ASK_PAGES);
                if ask_at >= waiting {
                    ask_at = 0;
                }
                let page: Vec<(String, String)> = b.st().local.job.iter().flat_map(|j| &j.sent).skip(ask_at).take(max).cloned().collect();
                asked_pages += 1;
                let last = ask_at + page.len() >= waiting;
                if asked_pages >= pages || last {
                    (asked_pages, next_ask) = (0, now + every);
                }
                let Some((over, again)) = ask_all(b, &page).await else {
                    (asked_pages, next_ask) = (0, now + every);
                    continue;
                };
                for (id, end) in over {
                    if end.0 == "review" {
                        hold(b, &id);
                    } else if let Some(p) = plays.get(&id) {
                        finish(b, number, p, end);
                    }
                }
                for id in again {
                    send_again(b, &mut alone, id);
                }
                // the ones with a result are gone from the list, and the next page moved up by as many
                let gone = waiting - b.st().local.job.as_ref().map_or(waiting, |j| j.sent.len().min(waiting));
                // back to the first ones from the end, also with more on their way there
                ask_at = if last { 0 } else { ask_at + page.len().saturating_sub(gone) };
                continue;
            }
            next_ask = now + ASK_EVERY_MS;
            if ask_at >= waiting.min(ASK_PAST) {
                (ask_at, next_ask) = (0, now + ASK_AGAIN_MS);
                continue;
            }
            let Some((id, submission)) = b.st().local.job.as_ref().and_then(|j| j.sent.get(ask_at).cloned()) else { continue };
            let Some(p) = plays.get(&id) else { break };
            let mut item = item_of(b, p);
            item.phase = "poll".into();
            item.submission_id = Some(submission);
            take_step(b, &mut item).await;
            if let Some(end) = result(&item) {
                finish(b, number, p, end);
            } else if item.phase == "send" {
                send_again(b, &mut alone, id);
            } else {
                ask_at += 1;
            }
            continue;
        }
        tokio::select! {
            Some(up) = uploads.join_next_with_id(), if !uploads.is_empty() => match up {
                Ok((task, ups)) => {
                    carried.remove(&task);
                    if ups.len() > 1 {
                        let went = ups.iter().any(|(_, up)| matches!(up, Uploaded::Sent(_)));
                        together = if went { usize::MAX } else { bundle::FIRST };
                    }
                    for (id, up) in ups {
                        match up {
                            Uploaded::Sent(submission) => {
                                if let Some(j) = b.st().local.job.as_mut().filter(|j| j.number == number) {
                                    j.take(Step::Sent(id, submission));
                                }
                            }
                            Uploaded::Over(end) => finish(b, number, &plays[&id], end),
                            Uploaded::Alone => alone.push_back(id),
                            Uploaded::Later => left.push_back(id),
                            Uploaded::Gone => {}
                        }
                    }
                }
                Err(e) => {
                    log!("local plays: an upload stopped ({e})");
                    let mut ids = carried.remove(&e.id()).unwrap_or_default();
                    if ids.len() > 1 {
                        together = bundle::FIRST;
                        alone.extend(ids);
                    } else if let Some(id) = ids.pop() {
                        finish(b, number, &plays[&id], ("failed", Some("It couldn't be sent.".into())));
                    }
                }
            },
            () = tokio::time::sleep(Duration::from_millis(100)) => {}
        }
    }
    {
        let mut s = b.st();
        let gone = matches!(s.local.job.as_ref(), Some(j) if j.number == number && !(left.is_empty() && alone.is_empty() && uploads.is_empty() && j.sent.is_empty() && j.held.is_empty()));
        if gone {
            log!("local plays: connected to another account, the rest aren't sent");
            s.local.job = None;
        } else if let Some(j) = s.local.job.as_mut().filter(|j| j.number == number) {
            j.over = true;
            log!("local plays: {} of {} went through", j.results.len(), j.plays.len());
        }
    }
    save(b).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT: i64 = 1_700_000_000_000;

    fn text(out: &mut Vec<u8>, s: &str) {
        out.push(0x0b);
        out.push(s.len() as u8);
        out.extend(s.as_bytes());
    }

    // a replay's header, which scores.db repeats for each play
    fn header(md5: &str, name: &str, at_ms: i64) -> Vec<u8> {
        let mut out = vec![3];
        out.extend(20_250_101i32.to_le_bytes());
        text(&mut out, md5);
        text(&mut out, name);
        text(&mut out, "");
        for n in [10u16, 0, 0, 90, 0, 0] {
            out.extend(n.to_le_bytes());
        }
        out.extend(900_000i32.to_le_bytes());
        out.extend([100, 0, 0]);
        out.extend(0i32.to_le_bytes());
        text(&mut out, "");
        out.extend(((at_ms + 62_135_596_800_000) * 10_000).to_le_bytes());
        out
    }

    fn file_name(md5: &str, at_ms: i64) -> String {
        format!("{md5}-{}.osr", (at_ms + 11_644_473_600_000) * 10_000)
    }

    fn saved(client: &str, name: &str, at: i64, key: u64) -> Saved {
        Saved { id: format!("{client}{key}"), client: client.into(), name: name.into(), md5: "ab".repeat(16), at, key: Some(key), combo: key, ..Default::default() }
    }

    #[test]
    fn stables_copies_of_lazer_plays_are_left_out() {
        let ids = |plays: &[Saved]| plays.iter().map(|p| p.id.clone()).collect::<Vec<_>>();
        let mut other_map = saved("stable", "someone", AT, 6);
        other_map.md5 = "cd".repeat(16);
        let mut plays = vec![
            // stable keeps the time to the second or so
            saved("stable", "Someone", AT - 400, 1),
            saved("stable", "someone", AT + 60_000, 2),
            // someone else's play of the same match
            saved("stable", "another", AT, 3),
            saved("lazer", "someone", AT, 4),
            other_map,
            saved("lazer", "someone", AT + 120_000, 7),
        ];
        // stable's, taken over by lazer too
        plays[0].copies = vec![5];
        let left = leave_out_converted(&mut plays, &[]);
        assert_eq!(ids(&left), ["stable1"]);
        assert_eq!(ids(&plays), ["stable2", "stable3", "lazer4", "stable6", "lazer7"]);
        assert_eq!(plays[2].copies, [1, 5], "known with it once it's sent");

        // the lazer one is on the site already, so it isn't read again
        let whose = saved("lazer", "someone", AT, 4).whose();
        let mut plays = vec![saved("stable", "someone", AT, 1), saved("stable", "someone", AT + 60_000, 2)];
        assert_eq!(ids(&leave_out_converted(&mut plays, &[(whose, AT)])), ["stable1"]);
        assert_eq!(ids(&plays), ["stable2"]);
        assert!(leave_out_converted(&mut plays, &[]).is_empty());
    }

    #[tokio::test]
    async fn a_search_lists_the_lazer_play_and_not_stables_copy() {
        let root = std::env::temp_dir().join(format!("hashi-converted-{}", uuid::Uuid::new_v4()));
        let replays_dir = root.join("Data/r");
        std::fs::create_dir_all(&replays_dir).unwrap();
        std::fs::create_dir_all(root.join("Songs")).unwrap();
        let md5 = "ab".repeat(16);
        let write = |name: &str, version: i32, at: i64| {
            let mut osr = header(&md5, "someone", at);
            osr[1..5].copy_from_slice(&version.to_le_bytes());
            osr.extend(4i32.to_le_bytes());
            osr.extend([1, 2, 3, 4]);
            osr.extend(77i64.to_le_bytes());
            std::fs::write(replays_dir.join(name), osr).unwrap();
        };
        write("original.osr", 30_000_016, AT);
        write("converted.osr", 20_250_101, AT);
        write("stable.osr", 20_250_101, AT + 60_000);
        let (b, dir) = crate::auth::tests::test_bridge("http://127.0.0.1:1");
        b.st().reader.stable_dirs = Some((root.clone(), root.join("Songs")));
        b.st().reader.lazer_files_dir = root.join("nowhere");
        let (plays, _) = find(&b).await.unwrap();
        let mut found: Vec<_> = plays.iter().map(|p| (p.client.as_str(), p.at, p.copies.len())).collect();
        found.sort_unstable();
        assert_eq!(found, [("lazer", AT, 1), ("stable", AT + 60_000, 0)]);
        assert_eq!(b.st().local.found["stable"], 2);
        for d in [root, dir] {
            std::fs::remove_dir_all(d).ok();
        }
    }

    #[tokio::test]
    async fn lazer_plays_sent_before_are_still_told_by_their_copies() {
        let (b, dir) = crate::auth::tests::test_bridge("http://127.0.0.1:1");
        b.st().config.connection = Some(Default::default());
        let account = binding(&b.st()).unwrap();
        let file = known_file(&b, &account_key(&account));
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file.with_extension("dat"), b"1.3.2's").unwrap();
        load_known(&b, &account).await;
        assert!(!file.with_extension("dat").exists());
        for p in [saved("lazer", "someone", AT, 4), saved("stable", "someone", AT + 5000, 8)] {
            add_known(&mut b.st().local, &account, &p);
        }
        save_known(&b).await;
        b.st().local.known = None;
        load_known(&b, &account).await;
        {
            let s = b.st();
            let keys = &s.local.known.as_ref().unwrap().keys;
            let lazer = keys[&4];
            assert_eq!((lazer.combo, lazer.original, lazer.at), (4, saved("lazer", "someone", AT, 4).whose(), AT));
            assert_eq!((keys[&8].combo, keys[&8].original), (8, 0));
        }
        std::fs::remove_dir_all(dir).ok();
    }

    #[tokio::test]
    async fn a_new_connection_asks_about_everything_again() {
        let (b, dir) = crate::auth::tests::test_bridge("http://127.0.0.1:1");
        let on = |id: &str| Binding { issuer: Value::Null, environment: Value::Null, user_id: json!(1), installation_id: json!(id) };
        let (old, new) = (on("old"), on("new"));
        let kept = |b: &Arc<Bridge>| b.st().local.known.as_ref().unwrap().keys.len();
        let file = known_file(&b, &account_key(&old));
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file.with_extension("plays"), b"1.3.4's").unwrap();
        load_known(&b, &old).await;
        assert!(!file.with_extension("plays").exists());
        let p = saved("stable", "someone", AT, 8);
        add_known(&mut b.st().local, &old, &p);
        save_known(&b).await;

        // in memory, and read back from disk
        load_known(&b, &new).await;
        assert_eq!(kept(&b), 0);
        b.st().local.known = None;
        load_known(&b, &old).await;
        assert_eq!(kept(&b), 1, "the same connection keeps it");
        b.st().local.known = None;
        load_known(&b, &new).await;
        assert_eq!(kept(&b), 0);

        // one still being sent for the old connection
        add_known(&mut b.st().local, &old, &p);
        assert_eq!(kept(&b), 0);
        add_known(&mut b.st().local, &new, &p);
        assert_eq!(kept(&b), 1);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn maps_only_lazer_has() {
        let root = std::env::temp_dir().join(format!("hashi-borrow-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let mut maps = LazerMaps::new();
        let mut plays = vec![];
        for (mode, title) in [(3, "mania"), (0, "circles")] {
            let osu = format!("osu file format v14\n[General]\nMode: {mode}\n[Metadata]\nTitle:{title}\nArtist:A\nVersion:v\n[Difficulty]\nCircleSize:4\n");
            let md5 = replays::md5_hex(osu.as_bytes());
            let file = root.join(title);
            std::fs::write(&file, osu).unwrap();
            maps.insert(md5.clone(), (file, Some("bg".into())));
            plays.push(Saved { md5, ..Default::default() });
        }
        maps.insert("gone".into(), (root.join("gone"), None));
        plays.extend(["gone", "drill", "cut"].map(|md5| Saved { md5: md5.into(), ..Default::default() }));
        borrow_charts(&mut plays, &maps);
        add_charts(&mut plays, HashMap::new(), &HashMap::new());
        let made = HashMap::from([("drill".to_string(), Some(("Song".to_string(), "part".to_string()))), ("cut".into(), None)]);
        leave_out_made(&mut plays, &made);
        let seen: Vec<_> = plays.iter().map(|p| (p.title.as_str(), p.keys, p.missing, p.cover.is_some())).collect();
        assert_eq!(
            seen,
            [("mania", Some(4), None, true), ("circles", None, Some("convert"), true), ("", None, Some("map"), false), ("Song", None, Some("practice"), false), ("", None, Some("practice"), false)]
        );
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn maps_from_osus_own_list() {
        let root = std::env::temp_dir().join(format!("hashi-list-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(root.join("sub/1 A - B")).unwrap();
        std::fs::write(root.join("sub/1 A - B/b.osu"), "").unwrap();
        std::fs::create_dir_all(root.join("2  -")).unwrap();
        std::fs::write(root.join("2  -/d.osu"), "").unwrap();
        let mut db = 20_250_107i32.to_le_bytes().to_vec();
        db.extend([0; 4 + 1 + 8]);
        text(&mut db, "me");
        db.extend(4i32.to_le_bytes());
        // the third one's file is gone, the last has no title and so a folder that ends in a space
        for (md5, mode, file, id, title, folder) in [
            ("aa", 0u8, "b.osu", 0i32, "B", "sub\\1 A - B"),
            ("bb", 3, "b.osu", 123, "B", "sub\\1 A - B"),
            ("cc", 3, "c.osu", 0, "B", "sub\\1 A - B"),
            ("dd", 3, "d.osu", 5, "", "2  - "),
        ] {
            for s in ["A", "", title, "原題", "C", "Hard", "a.mp3", md5, file] {
                text(&mut db, s);
            }
            db.extend([0; 1 + 6 + 8 + 4]);
            db.extend(7f32.to_le_bytes());
            db.extend([0; 4 + 4 + 8]);
            // one star rating as a float, one as a double, as older versions wrote them
            db.extend([1, 0, 0, 0, 8, 0, 0, 0, 0, 0x0c, 0, 0, 0, 0]);
            db.extend([1, 0, 0, 0, 8, 0, 0, 0, 0, 0x0d, 0, 0, 0, 0, 0, 0, 0, 0]);
            db.extend([0; 8 + 12]);
            db.extend(2i32.to_le_bytes());
            db.extend([0; 2 * 17]);
            db.extend(id.to_le_bytes());
            db.extend([0; 8 + 4 + 2 + 4]);
            db.push(mode);
            text(&mut db, "");
            text(&mut db, "tags");
            db.extend([0; 2 + 1 + 1 + 8 + 1]);
            text(&mut db, folder);
            db.extend([0; 8 + 5 + 4 + 1]);
        }
        let wanted = ["aa", "bb", "cc", "dd"].map(String::from).into();
        let found = listed_charts(&db, &root, &wanted).unwrap();
        assert_eq!(found.len(), 3);
        assert_eq!(found["dd"].1.title, "原題");
        assert!(!found["aa"].1.mania);
        let (file, c) = &found["bb"];
        assert!(file.is_file() && c.mania);
        assert_eq!((c.artist.as_str(), c.title.as_str(), c.version.as_str(), c.keys, c.id), ("A", "B", "Hard", 7, Some(123)));
        assert_eq!(found["aa"].1.id, None, "0 is a map never submitted");
        assert!(listed_charts(&db[..db.len() - 5], &root, &wanted).is_none());
        std::fs::remove_dir_all(root).ok();
    }

    async fn until(what: &str, mut done: impl FnMut() -> bool) {
        for _ in 0..400 {
            if done() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("never: {what}");
    }

    #[test]
    fn replays_the_site_cant_take() {
        let file = std::env::temp_dir().join(format!("hashi-odd-{}.osr", uuid::Uuid::new_v4()));
        let read = |md5: &str, at: i64| {
            let mut osr = header(md5, "someone", at);
            osr.extend(4i32.to_le_bytes());
            osr.extend([1, 2, 3, 4]);
            osr.extend(77i64.to_le_bytes());
            std::fs::write(&file, osr).unwrap();
            read_replay(&file).is_some()
        };
        let md5 = "0123456789ABCDEF0123456789abcdef";
        assert!(read(md5, AT));
        assert!(!read("", AT) && !read("123", AT) && !read(&md5.replace('0', "g"), AT));
        assert!(!read(md5, DATES.end) && !read(md5, DATES.start - 1) && read(md5, DATES.start));
        std::fs::remove_file(file).ok();
    }

    #[tokio::test]
    async fn one_refused_play_doesnt_end_the_search() {
        use axum::http::StatusCode;
        use axum::routing::post;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let calls = Arc::new(AtomicUsize::new(0));
        let c = calls.clone();
        let app = axum::Router::new().route("/api/local-imports/check", post(move |q: String| async move {
            c.fetch_add(1, Ordering::SeqCst);
            let q: Value = serde_json::from_str(&q).unwrap();
            let plays = q["plays"].as_array().unwrap();
            if plays.iter().any(|p| p["chart_md5"] == "odd") {
                return (StatusCode::BAD_REQUEST, json!({ "error": { "code": "invalid_check" } }).to_string());
            }
            let all: Vec<Value> = plays.iter().map(|p| json!({ "id": p["id"], "status": if p["chart_md5"] == "had" { "tracked" } else { "new" } })).collect();
            (StatusCode::OK, json!({ "plays": all }).to_string())
        }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let (b, dir) = crate::auth::tests::test_bridge(&origin);
        {
            let mut s = b.st();
            s.config.key = Some(crate::auth::tests::new_key());
            s.config.connection = Some(Default::default());
            s.connection.status = "connected".into();
            s.access_token = Some("t".into());
            s.access_expires_at = now_ms() + 3_600_000;
            s.caps = Some(json!({ "issuer": origin, "api_prefix": "/api", "local_import": { "enabled": true, "check_max_items": 16, "checks_per_minute": 600 } }));
        }
        let plays = |odd: &[usize]| (0..40).map(|i| Saved { id: i.to_string(), at: AT, md5: if odd.contains(&i) { "odd" } else if i % 2 == 0 { "had" } else { "new" }.into(), ..Default::default() }).collect::<Vec<_>>();
        let mut some = plays(&[21]);
        assert_eq!(ask_site(&b, &mut some).await, Ok(()));
        for (i, p) in some.iter().enumerate() {
            assert_eq!(p.missing, if i == 21 { Some("refused") } else if i % 2 == 0 { Some("tracked") } else { None }, "{i}");
        }
        assert_eq!(b.st().local.checked, (40, 40));
        // three batches, one of them halved four times
        assert_eq!(calls.load(Ordering::SeqCst), 3 + 2 * 4);
        server.abort();
        std::fs::remove_dir_all(dir).ok();
    }

    #[tokio::test]
    async fn a_check_outlasts_the_site_restarting() {
        use axum::http::StatusCode;
        use axum::routing::post;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let (tokens, checks) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let down = |n: &AtomicUsize, times: usize| n.fetch_add(1, Ordering::SeqCst) < times;
        let (t, c) = (tokens.clone(), checks.clone());
        let app = axum::Router::new()
            .route("/token", post(move || async move {
                if down(&t, 6) {
                    return (StatusCode::BAD_GATEWAY, String::new());
                }
                (StatusCode::OK, json!({ "access_token": "new", "expires_in": 3600 }).to_string())
            }))
            .route("/api/local-imports/check", post(move |q: String| async move {
                if q.contains("refused") {
                    return (StatusCode::NOT_FOUND, [("retry-after", "1")], String::new());
                }
                if down(&c, 5) {
                    return (StatusCode::SERVICE_UNAVAILABLE, [("retry-after", "1")], String::new());
                }
                (StatusCode::OK, [("retry-after", "0")], json!({ "plays": [] }).to_string())
            }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let (b, dir) = crate::auth::tests::test_bridge(&origin);
        {
            let mut s = b.st();
            s.config.key = Some(crate::auth::tests::new_key());
            s.config.connection = Some(crate::types::Connection { refresh_token: Some("r".into()), ..Default::default() });
            s.caps = Some(json!({ "issuer": origin, "api_prefix": "/api", "token_endpoint": format!("{origin}/token") }));
        }
        assert_eq!(check(&b, &json!({ "plays": [] })).await, Ok(json!({ "plays": [] })));
        assert_eq!((tokens.load(Ordering::SeqCst), checks.load(Ordering::SeqCst)), (7, 6));
        // a real answer isn't asked for again
        assert_eq!(check(&b, &json!({ "plays": ["refused"] })).await, Err(Unchecked::Failed("the check answered 404".into())));
        server.abort();
        std::fs::remove_dir_all(dir).ok();
    }

    #[tokio::test]
    async fn found_checked_and_sent() {
        use axum::extract::{Path as Part, State};
        use axum::http::{HeaderMap, StatusCode};
        use axum::routing::{get, post, put};
        use std::sync::Mutex;

        let body = |v: Value| v.to_string();
        #[derive(Default)]
        struct Site {
            // by md5: what becomes of the play
            fate: HashMap<String, &'static str>,
            reserved: Vec<(String, Value)>,
            limited: bool,
            // no results yet, for all of them or the first few
            slow: bool,
            stuck: usize,
            completes: usize,
            auto: bool,
            asked_held: usize,
            uploads: usize,
        }
        type S = State<Arc<Mutex<Site>>>;
        let md5_of = |s: &Site, id: &str| s.reserved[id.parse::<usize>().unwrap()].1["chart"]["md5"].as_str().unwrap().to_string();
        let app = axum::Router::new()
            .route("/api/local-imports/check", post(move |State(st): S, q: String| async move {
                let q: Value = serde_json::from_str(&q).unwrap();
                let s = st.lock().unwrap();
                let plays: Vec<Value> = q["plays"].as_array().unwrap().iter().map(|p| {
                    let fate = s.fate[p["chart_md5"].as_str().unwrap()];
                    let status = if ["tracked", "deleted", "rejected"].contains(&fate) { fate } else { "new" };
                    json!({ "id": p["id"], "status": status, "chart_known": fate == "held", "error": { "code": "x", "message": "No." } })
                }).collect();
                body(json!({ "plays": plays }))
            }))
            .route("/api/submissions", post(move |State(st): S, headers: HeaderMap, m: String| async move {
                let m: Value = serde_json::from_str(&m).unwrap();
                let mut s = st.lock().unwrap();
                if !std::mem::replace(&mut s.limited, true) {
                    return (StatusCode::TOO_MANY_REQUESTS, [("retry-after", "1")], body(json!({ "error": { "code": "rate_limited", "message": "Slow down." } })));
                }
                let id = s.reserved.len().to_string();
                s.reserved.push((headers["idempotency-key"].to_str().unwrap().into(), m));
                (StatusCode::OK, [("retry-after", "0")], body(json!({
                    "state": "awaiting_assets", "submission_id": id, "needs_replay": true, "needs_beatmap": false,
                    "replay_upload_path": format!("/api/submissions/{id}/replay"),
                })))
            }))
            .route("/api/submissions/{id}/replay", put(move |State(st): S, Part(id): Part<String>| async move {
                let mut s = st.lock().unwrap();
                s.uploads += 1;
                body(json!({ "state": if s.auto { "queued" } else { "awaiting_assets" }, "submission_id": id, "needs_replay": false }))
            }))
            .route("/api/submissions/{id}/complete", post(move |State(st): S| async move {
                st.lock().unwrap().completes += 1;
                (StatusCode::ACCEPTED, body(json!({ "state": "queued" })))
            }))
            .route("/api/local-imports/status", post(move |State(st): S, q: String| async move {
                let q: Value = serde_json::from_str(&q).unwrap();
                let mut s = st.lock().unwrap();
                let ids = q["submission_ids"].as_array().unwrap();
                assert!((1..=2).contains(&ids.len()));
                let all: Vec<Value> = ids.iter().map(|id| {
                    let mut r = match s.fate[&md5_of(&s, id.as_str().unwrap())] {
                        _ if s.slow || id.as_str().unwrap().parse::<usize>().unwrap() < s.stuck => json!({ "state": "queued", "review": null, "error": null }),
                        "held" => {
                            s.asked_held += 1;
                            json!({ "state": "accepted", "review": if s.asked_held == 1 { "held" } else { "clear" }, "error": null })
                        }
                        "new" => json!({ "state": "accepted", "review": "clear", "error": null }),
                        code => json!({ "state": "rejected", "review": null, "error": { "code": code, "message": "Because.", "osu_score_id": "8123136401" } }),
                    };
                    r["submission_id"] = id.clone();
                    r
                }).collect();
                body(json!({ "submissions": all }))
            }))
            .route("/api/submissions/{id}", get(move |State(st): S, Part(id): Part<String>| async move {
                let s = st.lock().unwrap();
                if s.slow {
                    return body(json!({ "state": "queued" }));
                }
                body(match s.fate[&md5_of(&s, &id)] {
                    "held" => json!({ "state": "accepted", "review": "held" }),
                    "new" => json!({ "state": "accepted", "review": "clear" }),
                    code => json!({ "state": "rejected", "error": { "code": code, "message": "Because.", "osu_score_id": "8123136401" } }),
                })
            }));

        let root = std::env::temp_dir().join(format!("hashi-local-{}", uuid::Uuid::new_v4()));
        let (replays_dir, set) = (root.join("Data/r"), root.join("Songs/1 A - B"));
        std::fs::create_dir_all(&replays_dir).unwrap();
        std::fs::create_dir_all(&set).unwrap();
        let site = Arc::new(Mutex::new(Site::default()));
        let fates = ["new", "tracked", "deleted", "rejected", "duplicate_play", "replay_on_another_account", "replay_no_frames", "held"];
        let mut charts = vec![];
        for (i, fate) in fates.into_iter().enumerate() {
            let osu = format!("osu file format v14\n[General]\nMode: 3\n[Metadata]\nTitle:{fate}\nArtist:A\nVersion:v\nBeatmapID:{}\n[Difficulty]\nCircleSize:7\n", i + 1);
            let md5 = replays::md5_hex(osu.as_bytes());
            // the site has this one's map, the computer doesn't
            if fate != "held" {
                std::fs::write(set.join(format!("{i}.osu")), &osu).unwrap();
            }
            let at = AT + i as i64 * 1000;
            let mut osr = header(&md5, "someone", at);
            osr.extend(4i32.to_le_bytes());
            osr.extend([1, 2, 3, 4]);
            osr.extend(77i64.to_le_bytes());
            // the same replay twice, as lazer keeps the ones it took over from stable: one play
            if fate == "tracked" {
                std::fs::write(replays_dir.join("copy.osr"), &osr).unwrap();
            }
            std::fs::write(replays_dir.join(file_name(&md5, at)), osr).unwrap();
            site.lock().unwrap().fate.insert(md5.clone(), fate);
            charts.push((md5, at));
        }
        // a practice map: the site has no fate for it, so being asked about it fails the scan
        let drill = "osu file format v14\n[General]\nMode: 3\n[Metadata]\nTitle:drill\nArtist:A\nVersion:Hashi practice, column 1 jacks\n[Difficulty]\nCircleSize:4\n";
        let drill_md5 = replays::md5_hex(drill.as_bytes());
        std::fs::write(set.join("drill.osu"), drill).unwrap();
        let mut osr = header(&drill_md5, "someone", AT - 1000);
        osr.extend(4i32.to_le_bytes());
        osr.extend([1, 2, 3, 4]);
        osr.extend(77i64.to_le_bytes());
        std::fs::write(replays_dir.join(file_name(&drill_md5, AT - 1000)), osr).unwrap();
        // scores.db: the first play, and one of the same map whose replay is gone
        let mut db = 20_250_101i32.to_le_bytes().to_vec();
        db.extend(1i32.to_le_bytes());
        text(&mut db, &charts[0].0);
        db.extend(2i32.to_le_bytes());
        for at in [AT, AT + 60_000] {
            db.extend(header(&charts[0].0, "someone", at));
            db.extend((-1i32).to_le_bytes());
            db.extend(0i64.to_le_bytes());
        }
        std::fs::write(root.join("scores.db"), db).unwrap();

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let app = app.with_state(site.clone());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let (b, dir) = crate::auth::tests::test_bridge(&origin);
        {
            let mut s = b.st();
            s.config.key = Some(crate::auth::tests::new_key());
            s.config.connection = Some(Default::default());
            s.connection.status = "connected".into();
            s.access_token = Some("test-access".into());
            s.access_expires_at = now_ms() + 3_600_000;
            s.caps = Some(json!({ "issuer": origin, "api_prefix": "/api", "local_import": { "enabled": true, "reservations_per_minute": 600 } }));
            s.reader.stable_dirs = Some((root.clone(), root.join("Songs")));
        }

        // the window closing while it looks
        let looking = tokio::spawn({
            let b = b.clone();
            async move { scan(&b).await.is_ok() }
        });
        tokio::task::yield_now().await;
        assert!(b.st().local.scanning);
        looking.abort();
        let _ = looking.await;
        assert!(!b.st().local.scanning);

        let found = scan(&b).await.unwrap();
        let found = found["plays"].as_array().unwrap();
        let missing = |title: &str| found.iter().find(|p| p["title"] == title && p["missing"] != "replay").map(|p| p["missing"].clone()).unwrap();
        assert_eq!(found.len(), 10);
        assert_eq!(found.iter().filter(|p| p["missing"] == "replay").count(), 1);
        assert_eq!(missing("drill"), "practice");
        assert_eq!(missing("new"), Value::Null);
        assert_eq!(missing("tracked"), "tracked");
        assert_eq!(missing("deleted"), "deleted");
        assert_eq!(missing("rejected"), "refused");
        // its map is only on the site, so it has no title here
        assert_eq!(missing(""), Value::Null);
        let new = found.iter().find(|p| p["title"] == "new" && p["missing"].is_null()).unwrap();
        assert_eq!((&new["keys"], &new["at"], &new["client"], &new["name"], &new["map_id"]), (&json!(7), &json!(AT), &json!("stable"), &json!("someone"), &json!(1)));
        // what the page puts a map's plays together by, also with no title to go by
        assert!(found.iter().all(|p| p["map"].as_str().is_some_and(|m| m.len() == 32)));

        let first_found = b.st().local.found.clone();
        assert_eq!(first_found["stable"], 10, "the copy is the same play");

        // a folder lazer left behind, then a database that can't be read: stable's are still found
        let lazer = root.join("lazer");
        std::fs::create_dir_all(lazer.join("files")).unwrap();
        b.st().reader.lazer_files_dir = lazer.join("files");
        assert_eq!(games(&b), json!({ "stable": root.display().to_string() }));
        assert_eq!(find(&b).await.unwrap().0.len(), 8);
        assert!(!b.st().local.unread && !b.st().local.found.contains_key("lazer"));
        std::fs::write(lazer.join("client.realm"), "not a realm").unwrap();
        assert_eq!(games(&b)["lazer"], json!(lazer.display().to_string()));
        assert_eq!(find(&b).await.unwrap().0.len(), 8);
        assert!(b.st().local.unread && !b.st().local.found.contains_key("lazer"));

        // looked again: the two the site has aren't read or asked about, and still count once as found
        let again = scan(&b).await.unwrap();
        assert_eq!((&again["known"], &again["found"]["stable"]), (&json!(2), &json!(10)));
        assert_eq!(again["plays"].as_array().unwrap().len(), 8);
        assert!(again["plays"].as_array().unwrap().iter().all(|p| p["missing"] != "tracked" && p["missing"] != "deleted"));
        // read back from disk, the best of what the site has is still known
        let of = |title: &str| found.iter().find(|p| p["title"] == title && p["missing"] != "replay").unwrap();
        b.st().local.known = None;
        let account = binding(&b.st()).unwrap();
        load_known(&b, &account).await;
        let sibling = Saved { combo: u64::from_str_radix(of("tracked")["combo"].as_str().unwrap(), 16).unwrap(), ..Default::default() };
        let best = best_known(b.st().local.known.as_ref(), &[sibling]);
        assert_eq!(json!(best), json!({ of("tracked")["combo"].as_str().unwrap(): of("tracked")["accuracies"] }));
        let kept = std::fs::read_dir(&dir).unwrap().flatten().find(|e| e.file_name().to_string_lossy().starts_with("local-known-")).unwrap();
        assert_eq!(kept.metadata().unwrap().len(), 16 + 3 * KNOWN_BYTES as u64, "the two, and the copy's file");

        let ids = || found.iter().map(|p| p["id"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        let searched = b.st().local.plays.clone();
        assert!(send(&b, ids()));
        assert!(b.st().local.plays.is_empty(), "not kept twice");
        assert!(!send(&b, ids()), "one at a time");
        until("all sent", || !b.st().local.busy()).await;
        let now = status(&b, 0, false);
        let title = |id: &Value| found.iter().find(|p| p["id"] == *id).unwrap()["title"].as_str().unwrap().to_string();
        let results: HashMap<String, (Value, Value)> =
            now["job"]["results"].as_array().unwrap().iter().map(|r| (title(&r[0]), (r[1].clone(), r[2].clone()))).collect();
        assert_eq!(results.len(), 5);
        assert_eq!(results["new"].0, "sent");
        assert_eq!(results["duplicate_play"].0, "already");
        assert_eq!(results["replay_on_another_account"], (json!("taken"), json!("8123136401")));
        assert_eq!(results["replay_no_frames"], (json!("failed"), json!("Because.")));
        assert_eq!(results[""].0, "review");
        assert_eq!((&now["job"]["over"], &now["job"]["stopped"]), (&json!(true), &json!(false)));
        {
            let s = site.lock().unwrap();
            assert_eq!((s.reserved.len(), s.uploads), (5, 5));
            assert!(s.reserved.iter().all(|(key, m)| *key == format!("local:{}", m["replay"]["sha256"].as_str().unwrap()) && m["capture_kind"] == "local_import"));
            let known = s.reserved.iter().find(|(_, m)| s.fate[m["chart"]["md5"].as_str().unwrap()] == "held").unwrap();
            assert_eq!(known.1["chart"].as_object().unwrap().len(), 1);
        }
        assert!(queue::takes_new_plays(&b), "the local ones' limit isn't the new ones'");
        assert!(b.st().queue.items.is_empty());
        assert_eq!(std::fs::read_dir(&b.env.blob_dir).unwrap().count(), 0, "no copies left");

        // closed halfway and opened again: it goes on where it was, and nothing goes twice
        assert!(steer(&b, "seen"));
        {
            let mut s = site.lock().unwrap();
            assert_eq!(s.completes, 5);
            s.reserved.clear();
            (s.slow, s.auto, s.completes) = (true, true, 0);
        }
        b.st().caps.as_mut().unwrap()["local_import"]["status_max_items"] = json!(2);
        b.st().caps.as_mut().unwrap()["local_import"]["status_poll_seconds"] = json!(1);
        b.st().local.plays = searched.clone();
        assert!(send(&b, ids()));
        until("some sent", || b.st().local.job.as_ref().unwrap().sent.len() >= 2).await;
        assert!(steer(&b, "pause"));
        until("settled", || b.st().local.job.as_ref().unwrap().sent.len() == site.lock().unwrap().reserved.len()).await;
        save(&b).await;
        // cut short by a crash
        add_to(&dir.join(STEPS), "{\"Sent\":[\"half").await.unwrap();
        let read = read_job(&b).await.unwrap();
        let before = b.st().local.job.take().unwrap();
        assert!(before.results.is_empty());
        assert_eq!((&read.sent, read.paused, read.plays.len()), (&before.sent, true, before.plays.len()));
        // two pages of two in a row, with the first two plays the last to get their results
        b.st().caps.as_mut().unwrap()["local_import"]["checks_per_minute"] = json!(240);
        {
            let mut s = site.lock().unwrap();
            (s.slow, s.stuck) = (false, 2);
        }
        resume(&b).await;
        assert!(b.st().local.job.as_ref().unwrap().paused, "still paused");
        assert!(steer(&b, "resume"));
        until("the ones past the first two", || b.st().local.job.as_ref().unwrap().results.len() == 3).await;
        assert_eq!(b.st().local.job.as_ref().unwrap().sent.len(), 2);
        site.lock().unwrap().stuck = 0;
        until("the rest sent", || !b.st().local.busy()).await;
        {
            let s = b.st();
            let mut ends: Vec<&str> = s.local.job.as_ref().unwrap().results.iter().map(|(_, end, _)| end.as_str()).collect();
            ends.sort_unstable();
            assert_eq!(ends, ["already", "failed", "sent", "sent", "taken"]);
        }
        assert_eq!(site.lock().unwrap().completes, 0, "the site does it itself");
        assert_eq!(site.lock().unwrap().reserved.len(), 5);
        assert!(dir.join(FILE).is_file(), "kept until its end was shown");

        // paused: nothing more goes. stopped: what wasn't sent is still the player's to send
        assert!(steer(&b, "seen"));
        b.st().local.plays = searched.clone();
        assert!(send(&b, ids()));
        assert!(steer(&b, "pause"));
        tokio::time::sleep(Duration::from_millis(700)).await;
        let reserved = site.lock().unwrap().reserved.len();
        tokio::time::sleep(Duration::from_millis(700)).await;
        assert_eq!(site.lock().unwrap().reserved.len(), reserved);
        assert!(steer(&b, "stop"));
        until("stopped", || b.st().local.job.as_ref().unwrap().over).await;
        assert!(b.st().local.job.as_ref().unwrap().stopped);

        server.abort();
        std::fs::remove_dir_all(dir).ok();
        std::fs::remove_dir_all(root).ok();
    }

    #[tokio::test]
    async fn plays_waiting_under_an_old_connection_are_offered_again() {
        use axum::extract::State;
        use axum::routing::post;
        use std::sync::Mutex;

        #[derive(Default)]
        struct Site {
            link: &'static str,
            // by play: the connection it waits under
            waiting: HashMap<String, &'static str>,
            // the play and the connection of each offer
            offers: Vec<(String, &'static str)>,
            refused_once: bool,
            done: bool,
        }
        type S = State<Arc<Mutex<Site>>>;
        let app = axum::Router::new()
            .route("/api/local-imports/reserve", post(|State(st): S, q: String| async move {
                let q: Value = serde_json::from_str(&q).unwrap();
                let mut s = st.lock().unwrap();
                let link = s.link;
                let answers: Vec<Value> = q["plays"].as_array().unwrap().iter().map(|m| {
                    let id = m["replay"]["sha256"].as_str().unwrap().to_string();
                    s.offers.push((id.clone(), link));
                    s.waiting.insert(id.clone(), link);
                    json!({ "submission_id": id, "state": "queued", "error": null, "needs_replay": false, "needs_beatmap": false })
                }).collect();
                json!({ "plays": answers }).to_string()
            }))
            .route("/api/submissions", post(|State(st): S, m: String| async move {
                let m: Value = serde_json::from_str(&m).unwrap();
                let id = m["replay"]["sha256"].as_str().unwrap().to_string();
                let mut s = st.lock().unwrap();
                let link = s.link;
                s.offers.push((id.clone(), link));
                json!({ "submission_id": id, "state": "queued" }).to_string()
            }))
            .route("/api/local-imports/status", post(|State(st): S, q: String| async move {
                let q: Value = serde_json::from_str(&q).unwrap();
                let mut s = st.lock().unwrap();
                let all: Vec<Value> = q["submission_ids"].as_array().unwrap().iter().map(|id| {
                    if !s.done {
                        return json!({ "submission_id": id, "state": "queued" });
                    }
                    // one the site was at when the old connection ended
                    if !std::mem::replace(&mut s.refused_once, true) {
                        return json!({ "submission_id": id, "state": "rejected", "error": { "code": "installation_revoked", "message": "Gone." } });
                    }
                    assert_eq!(s.waiting[id.as_str().unwrap()], "new");
                    json!({ "submission_id": id, "state": "accepted", "review": "clear" })
                }).collect();
                json!({ "submissions": all }).to_string()
            }));
        let site = Arc::new(Mutex::new(Site { link: "old", ..Default::default() }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let app = app.with_state(site.clone());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let (b, dir) = crate::auth::tests::test_bridge(&origin);
        let connect = |link: &'static str| {
            site.lock().unwrap().link = link;
            let mut s = b.st();
            s.config.key = Some(crate::auth::tests::new_key());
            s.signing_key = None;
            s.config.connection = Some(crate::types::Connection { user_id: json!(1), installation_id: json!(link), ..Default::default() });
            s.connection.status = "connected".into();
            s.access_token = Some(link.into());
            s.access_expires_at = now_ms() + 3_600_000;
        };
        let disconnect = || {
            let mut s = b.st();
            s.config.connection = None;
            s.connection.status = "disconnected".into();
        };
        connect("old");
        b.st().caps = Some(json!({ "issuer": origin, "api_prefix": "/api", "local_import": {
            "enabled": true, "reservations_per_minute": 600, "status_max_items": 100, "status_poll_seconds": 1,
            "bundle": { "max_plays": 40, "max_bytes": 70_000 },
        } }));
        let plays: Vec<Saved> = (0..6).map(|i| {
            let (replay, chart) = (dir.join(format!("{i}.osr")), dir.join(format!("{i}.osu")));
            let (bytes, osu) = (format!("replay {i}"), format!("osu file format v14\n[General]\nMode: 3\n//{i}\n"));
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(&replay, &bytes).unwrap();
            std::fs::write(&chart, &osu).unwrap();
            Saved { id: replays::sha256_hex(bytes.as_bytes()), md5: replays::md5_hex(osu.as_bytes()), at: AT + i, replay, chart: Some(chart), ..saved("stable", "someone", AT + i, i as u64 + 1) }
        }).collect();
        let ids = || plays.iter().map(|p| p.id.clone()).collect::<Vec<_>>();
        let found = || plays.iter().map(|p| (p.id.clone(), p.clone())).collect();
        let waiting = |n: usize| b.st().local.job.as_ref().is_some_and(|j| j.sent.len() == n);
        let offers = |link: &str| site.lock().unwrap().offers.iter().filter(|(_, l)| *l == link).count();

        // the same one again: nothing goes twice
        b.st().local.plays = found();
        assert!(send(&b, ids()));
        until("all waiting", || waiting(6)).await;
        disconnect();
        tokio::time::sleep(Duration::from_millis(300)).await;
        connect("old");
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!((offers("old"), waiting(6)), (6, true));

        // a new one, and closed right after
        disconnect();
        connect("new");
        until("offered again", || offers("new") == 6 && waiting(6)).await;
        assert_eq!(b.st().local.job.as_ref().unwrap().account.installation_id, "new");
        save(&b).await;
        let read = read_job(&b).await.unwrap();
        assert_eq!((read.account.installation_id, read.sent.len()), (json!("new"), 6));

        // the refused one goes once more, and all of them get through
        site.lock().unwrap().done = true;
        until("all over", || !b.st().local.busy()).await;
        {
            let s = b.st();
            let results = &s.local.job.as_ref().unwrap().results;
            assert_eq!((results.len(), results.iter().all(|(_, r, _)| r == "sent")), (6, true), "{results:?}");
            assert_eq!(s.local.known.as_ref().unwrap().keys.len(), 6, "known under the new one");
        }
        assert_eq!(offers("new"), 7);

        // stopped: they aren't sent for the player again, the next search finds them
        site.lock().unwrap().done = false;
        assert!(steer(&b, "seen"));
        b.st().local.plays = found();
        assert!(send(&b, ids()));
        until("waiting again", || waiting(6)).await;
        assert!(steer(&b, "stop"));
        let before = offers("newer");
        disconnect();
        connect("newer");
        until("over", || !b.st().local.busy()).await;
        assert_eq!(offers("newer"), before);

        server.abort();
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn steps_gone_through_again() {
        let job = || Job {
            number: 0, id: String::new(), account: serde_json::from_value(json!({})).unwrap(), plays: vec![], sent: vec![], held: vec![], results: vec![],
            blobs: vec![], paused: false, stopped: false, over: false, wait_until: 0, kept: true, steps: vec![],
        };
        let text = |x: &str| x.to_string();
        let mut now = job();
        for id in ["a", "b", "c", "d", "e"] {
            now.take(Step::Sent(text(id), text("1")));
        }
        now.take(Step::Again(text("b")));
        now.take(Step::Over(text("a"), text("sent"), None));
        now.take(Step::Held(text("c")));
        now.take(Step::Sent(text("b"), text("2")));
        now.take(Step::Held(text("e")));
        now.take(Step::Over(text("e"), text("sent"), None));
        now.take(Step::Paused(true));
        let whole = |j: &Job| {
            let mut sent = j.sent.clone();
            sent.sort();
            (sent, j.held.clone(), j.results.clone(), j.paused, j.stopped)
        };
        let steps = now.steps.clone();
        let mut again = job();
        again.replay(steps.clone());
        assert_eq!(whole(&again), whole(&now));
        // over a job that has them already
        again.replay(steps);
        assert_eq!(whole(&again), whole(&now));
    }

    #[test]
    fn refused_by_the_check() {
        let after = |error: Value| {
            let mut p = Saved { missing: Some("map"), ..Default::default() };
            checked(&mut p, &json!({ "status": "rejected", "chart_known": false, "error": error }));
            (p.missing, p.refused, p.osu_score)
        };
        let taken = |id: Value| after(json!({ "code": "replay_on_another_account", "message": "No.", "osu_score_id": id }));
        assert_eq!(taken(json!("8123136401")), (Some("refused"), Some("No.".into()), Some("8123136401".into())));
        for id in [Value::Null, json!(""), json!("1/../2"), json!(5)] {
            assert_eq!(taken(id), (Some("refused"), Some("No.".into()), None));
        }
        assert_eq!(after(json!({ "code": "not_mania", "message": "No." })), (Some("convert"), None, None));
    }

    #[tokio::test]
    #[ignore = "reads this computer's own lazer"]
    async fn lazer_backgrounds_here() {
        let (b, dir) = crate::auth::tests::test_bridge("http://localhost:3000");
        let (files, _) = lazer_replays(&b.env.lazer_dir.join("files")).unwrap();
        let found = files.iter().filter(|(_, _, cover)| cover.as_ref().is_some_and(|f| f.is_file())).count();
        println!("{found} of {} lazer plays have their background", files.len());
        assert!(found > 0);
        std::fs::remove_dir_all(dir).ok();
    }

    #[tokio::test]
    #[ignore = "reads this computer's own osu!"]
    async fn scan_here() {
        let (b, dir) = crate::auth::tests::test_bridge("http://localhost:3000");
        b.st().reader.lazer_files_dir = b.env.lazer_dir.join("files");
        for _ in 0..2 {
            let at = std::time::Instant::now();
            let v = find(&b).await.unwrap().0;
            println!("{:?} {}", at.elapsed(), status(&b, 0, false));
            for client in ["stable", "lazer"] {
                let of = v.iter().filter(|p| p.client == client);
                let with = |has: fn(&&Saved) -> bool| of.clone().filter(has).count();
                println!("{client}: {} of {} with osu!'s id, {} with their map's", with(|p| p.online_id.is_some()), of.clone().count(), with(|p| p.map_id.is_some()));
            }
            let v = json!({ "plays": v.iter().map(Saved::public).collect::<Vec<_>>() });
            let mut by: BTreeMap<String, usize> = BTreeMap::new();
            for p in v["plays"].as_array().unwrap() {
                *by.entry(format!("{} {} {}", p["client"], p["name"], p["missing"])).or_default() += 1;
            }
            println!("{by:#?}");
            for p in v["plays"].as_array().unwrap().iter().step_by(25) {
                println!("{p}");
            }
        }
        std::fs::remove_dir_all(dir).ok();
    }

    // as if the site had every play here: a search after reads none and counts each one once
    #[tokio::test]
    #[ignore = "reads this computer's own osu!"]
    async fn all_known_here() {
        let (b, dir) = crate::auth::tests::test_bridge("http://localhost:3000");
        b.st().reader.lazer_files_dir = b.env.lazer_dir.join("files");
        let account = Binding { issuer: Value::Null, environment: Value::Null, user_id: Value::Null, installation_id: Value::Null };
        let (first, _) = find(&b).await.unwrap();
        let found = b.st().local.found.clone();
        b.st().local.known = Some(Known { account: account_key(&account), connection: connection_key(&account), since: now_ms(), keys: HashMap::new(), changed: false });
        for p in &first {
            add_known(&mut b.st().local, &account, p);
        }
        let copies: usize = first.iter().map(|p| p.copies.len()).sum();
        // as scan starts
        b.st().local.found.clear();
        let at = std::time::Instant::now();
        let (again, known) = find(&b).await.unwrap();
        println!("first: {found:?}, {copies} copies. again in {:?}: {:?}, {known} known, {} read", at.elapsed(), b.st().local.found, again.len());
        assert_eq!(b.st().local.found, found);
        assert!(again.iter().all(|p| p.key.is_none()), "only plays without a replay file are left");
        std::fs::remove_dir_all(dir).ok();
    }
}
