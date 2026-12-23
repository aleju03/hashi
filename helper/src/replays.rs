use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use md5::{Digest as _, Md5};
use serde::{Deserialize, Serialize};
use sha2::Sha256;

use crate::types::{Blob, Cover, Item, ItemError};
use crate::{iso_from_ms, log, now_ms, osr, queue, Bridge, AUTOMATED_MODS, REPLAY_TICK_TOLERANCE_MS, REPLAY_WAIT_MS};

// lazer saves the replay under its hash with no name, so look at what got written since the play
const LAZER_SCAN_MS: i64 = 2000;
// a new play's replay is dated when it ended, give or take a second
const OLD_REPLAY_MS: i64 = 10 * 60_000;
// lazer's replay is dated before its results come up, a later one is from the next attempt
const LATER_REPLAY_MS: i64 = 5000;
// enough for the header up to its date, past lazer's life bar
const LAZER_HEAD_BYTES: usize = 64 * 1024;

pub(crate) struct Fresh {
    name: String,
    // lazer: the full path, stable: in Data/r
    path: Option<PathBuf>,
    md5: String,
    // stable: from the file name, lazer: mtime
    at: i64,
    // lazer: the date in its header
    played_at: Option<i64>,
    seen_at: i64,
}

#[derive(Default)]
pub(crate) struct Replays {
    seen: HashSet<String>,
    fresh: Vec<Fresh>,
    // Data/r's mtime at the last full look
    dir_stamp: Option<std::time::SystemTime>,
    dir: Option<PathBuf>,
    // path -> mtime
    seen_lazer: HashMap<PathBuf, i64>,
    fresh_lazer: Vec<Fresh>,
    last_lazer_scan: i64,
    matching: bool,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ChartEntry {
    size: u64,
    mtime_ms: f64,
    md5: String,
}

pub(crate) fn md5_hex(bytes: &[u8]) -> String {
    hex(&Md5::digest(bytes))
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn mtime_ms(meta: &std::fs::Metadata) -> f64 {
    meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0.0, |d| d.as_secs_f64() * 1000.0)
}

fn scan_replay_dir(b: &Arc<Bridge>, initial: bool) {
    // a new file bumps the folder's mtime. a second one in the same tick wouldn't, so a fresh
    // mtime gets looked at again
    let path = b.replay_dir();
    // once the reader says where stable is, what's already in there is old
    let initial = {
        let mut s = b.st();
        let moved = s.replays.dir.as_ref() != Some(&path);
        if moved {
            s.replays.dir = Some(path.clone());
            s.replays.dir_stamp = None;
            log!("replays: looking in {}", path.display());
        }
        initial || moved
    };
    let Ok(stamp) = std::fs::metadata(&path).and_then(|m| m.modified()) else { return };
    // FAT32 and exFAT drives don't move a folder's time when a file is added to it, so while a
    // stable play waits for its replay the folder is always read
    let waiting = b.st().queue.items.iter().any(|i| i.phase == "waiting_replay" && !i.play.is_lazer());
    if !waiting && b.st().replays.dir_stamp == Some(stamp) {
        return;
    }
    let Ok(dir) = std::fs::read_dir(&path) else { return };
    let names: Vec<String> = dir.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    let settled = stamp.elapsed().is_ok_and(|d| d > Duration::from_secs(2));
    let mut s = b.st();
    s.replays.dir_stamp = settled.then_some(stamp);
    for name in names {
        if s.replays.seen.contains(&name) {
            continue;
        }
        let Some((md5, ended_at)) = osr::parse_replay_name(&name) else { continue };
        s.replays.seen.insert(name.clone());
        if initial {
            continue;
        }
        // imported replays keep their old time
        if (now_ms() - ended_at).abs() > REPLAY_WAIT_MS {
            log!("ignore {name}: its time is not recent (an imported replay?)");
            continue;
        }
        s.replays.fresh.push(Fresh { path: Some(path.join(&name)), name, md5, at: ended_at, played_at: None, seen_at: now_ms() });
    }
}

pub(crate) fn watch_replay_dir(b: &Arc<Bridge>) {
    scan_replay_dir(b, true);
    let b2 = b.clone();
    // polled, fs events miss stuff under wine anyway
    b.spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(2));
        loop {
            tick.tick().await;
            scan_replay_dir(&b2, false);
            let b3 = b2.clone();
            b2.spawn(async move { match_replays(&b3).await });
        }
    });
}

fn scan_lazer_files(files: &Path, since: f64, seen: &HashMap<PathBuf, i64>) -> Vec<Fresh> {
    let mut found = vec![];
    let Ok(tops) = std::fs::read_dir(files) else { return found };
    for a in tops.flatten().filter(|a| a.file_name().len() == 1) {
        let Ok(subs) = std::fs::read_dir(a.path()) else { continue };
        for ab in subs.flatten() {
            // a new file bumps its folder's mtime, so most folders are skipped here
            let Ok(st) = ab.metadata() else { continue };
            if mtime_ms(&st) < since {
                continue;
            }
            let Ok(names) = std::fs::read_dir(ab.path()) else { continue };
            for f in names.flatten() {
                let file = f.path();
                if seen.contains_key(&file) {
                    continue;
                }
                let Ok(fst) = f.metadata() else { continue };
                if !fst.is_file() || mtime_ms(&fst) < since {
                    continue;
                }
                let md5 = read_head(&file, 39).and_then(|h| osr::lazer_replay_md5(&h));
                // only replays get read further, the rest of files/ can be audio and such
                let played_at = md5
                    .as_ref()
                    .and_then(|_| read_head(&file, LAZER_HEAD_BYTES))
                    .and_then(|h| osr::parse_osr(&h).ok())
                    .map(|h| h.played_at)
                    .filter(|at| *at > 0);
                found.push(Fresh {
                    name: f.file_name().to_string_lossy().into_owned(),
                    path: Some(file),
                    md5: md5.unwrap_or_default(),
                    at: mtime_ms(&fst) as i64,
                    played_at,
                    seen_at: now_ms(),
                });
            }
        }
    }
    found
}

fn read_head(file: &Path, n: usize) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut buf = vec![0; n];
    let mut f = std::fs::File::open(file).ok()?;
    let mut got = 0;
    while got < n {
        match f.read(&mut buf[got..]).ok()? {
            0 => break,
            k => got += k,
        }
    }
    buf.truncate(got);
    Some(buf)
}

pub(crate) async fn match_replays(b: &Arc<Bridge>) {
    let (waiting, lazer_since, files) = {
        let mut s = b.st();
        if s.replays.matching {
            return;
        }
        s.replays.matching = true;
        let now = now_ms();
        s.replays.fresh.retain(|f| now - f.seen_at <= REPLAY_WAIT_MS);
        s.replays.fresh_lazer.retain(|f| now - f.seen_at <= REPLAY_WAIT_MS);
        let waiting: Vec<Item> = s.queue.items.iter().filter(|i| i.phase == "waiting_replay").cloned().collect();
        let lazer_since = waiting.iter().filter(|i| i.play.is_lazer()).map(|i| i.detected_at_ms).min();
        let due = now - s.replays.last_lazer_scan >= LAZER_SCAN_MS;
        if lazer_since.is_some() && due {
            s.replays.last_lazer_scan = now;
        }
        (waiting, lazer_since.filter(|_| due), s.reader.lazer_files_dir.clone())
    };

    if let Some(since) = lazer_since {
        let since = since - REPLAY_TICK_TOLERANCE_MS;
        let seen = {
            let mut s = b.st();
            // the oldest waiting play only gets newer, so files from before it never come up again
            s.replays.seen_lazer.retain(|_, at| *at >= since);
            s.replays.seen_lazer.clone()
        };
        let found = tokio::task::spawn_blocking(move || scan_lazer_files(&files, since as f64, &seen)).await.unwrap_or_default();
        let mut s = b.st();
        for f in found {
            s.replays.seen_lazer.insert(f.path.clone().unwrap(), f.at);
            if !f.md5.is_empty() {
                s.replays.fresh_lazer.push(f);
            }
        }
    }

    let mut matched: HashSet<&str> = HashSet::new();
    for item in &waiting {
        let lazer = item.play.is_lazer();
        let file = {
            let mut s = b.st();
            let pool = if lazer { &mut s.replays.fresh_lazer } else { &mut s.replays.fresh };
            let idx = closest_replay(pool, item, waiting.iter().filter(|o| o.id != item.id && !matched.contains(o.id.as_str())));
            idx.map(|i| pool.remove(i))
        };
        if let Some(file) = file {
            matched.insert(&item.id);
            if let Err(e) = attach_replay(b, &item.id, file).await {
                queue::fail(b, &item.id, "failed", "replay_unreadable", &e);
            }
        } else if now_ms() - item.detected_at_ms > REPLAY_WAIT_MS {
            queue::fail(b, &item.id, "failed", "no_replay", "osu! saved no replay for this play.");
        }
    }
    b.st().replays.matching = false;
}

fn could_be(f: &Fresh, item: &Item) -> bool {
    f.md5 == item.play.beatmap_md5
        && if item.play.is_lazer() {
            // lazer's file has no time in its name, it just has to be written after the play, and
            // not be dated after it was seen to end
            f.at >= item.detected_at_ms - REPLAY_TICK_TOLERANCE_MS && f.played_at.is_none_or(|at| at <= item.detected_at_ms + LATER_REPLAY_MS)
        } else {
            (f.at - item.detected_at_ms).abs() <= REPLAY_TICK_TOLERANCE_MS
        }
}

// a quick retry of the same map has two plays and two files close together, each play takes the
// nearest file that isn't nearer to another play
fn closest_replay<'a>(pool: &[Fresh], item: &Item, others: impl Iterator<Item = &'a Item> + Clone) -> Option<usize> {
    let gap = |f: &Fresh, i: &Item| (f.at - i.detected_at_ms).abs();
    pool.iter()
        .enumerate()
        .filter(|(_, f)| could_be(f, item))
        .filter(|(_, f)| !others.clone().any(|o| o.play.is_lazer() == item.play.is_lazer() && could_be(f, o) && gap(f, o) < gap(f, item)))
        .min_by_key(|(_, f)| gap(f, item))
        .map(|(i, _)| i)
}

async fn attach_replay(b: &Arc<Bridge>, id: &str, file: Fresh) -> Result<(), String> {
    let full = file.path.clone().unwrap_or_else(|| b.replay_dir().join(&file.name));
    // osu! might still be writing it: same size and time twice in a row, then read it once
    let stamp = || async {
        let st = tokio::fs::metadata(&full).await.map_err(|e| e.to_string())?;
        Ok::<_, String>((st.len(), st.modified().ok()))
    };
    let mut got = None;
    for _ in 0..20 {
        let a = stamp().await?;
        tokio::time::sleep(Duration::from_millis(250)).await;
        let c = stamp().await?;
        if a == c {
            if c.0 > crate::MAX_REPLAY_BYTES {
                return Err(format!("{} is bigger than {} MB.", file.name, crate::MAX_REPLAY_BYTES >> 20));
            }
            let bytes = crate::read_capped(&full, crate::MAX_REPLAY_BYTES).await.map_err(|e| e.to_string())?;
            if let Ok(header) = osr::parse_osr(&bytes) {
                if bytes.len() as u64 == c.0 && header.complete {
                    got = Some((bytes, header));
                    break;
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    let Some((bytes, header)) = got else {
        return Err(format!("{} never became a complete replay.", file.name));
    };
    let Some(item) = b.st().queue.items.iter().find(|i| i.id == id).cloned() else { return Ok(()) };
    if header.mode != 3 {
        queue::fail(b, id, "failed", "not_mania", "The replay is not a mania play.");
        return Ok(());
    }
    if header.beatmap_md5.as_deref().map(str::to_lowercase).as_deref() != Some(item.play.beatmap_md5.as_str()) {
        queue::fail(b, id, "failed", "replay_mismatch", "The replay header names a different chart.");
        return Ok(());
    }
    // lazer's file for a replay downloaded just before watching it looks new, its date doesn't
    if header.played_at > 0 && header.played_at < item.detected_at_ms - OLD_REPLAY_MS {
        log!("drop (watched replay, the file is from {}): {}", iso_from_ms(header.played_at), file.name);
        queue::remove(b, id);
        return Ok(());
    }
    if header.mods & AUTOMATED_MODS != 0 {
        queue::fail(b, id, "failed", "automated", "The replay carries automated mods.");
        return Ok(());
    }

    let mut replay = keep_blob(b, &bytes).await?;
    replay.source = Some(full.to_string_lossy().into_owned());
    replay.played_at = Some(iso_from_ms(header.played_at));
    log!("replay {} matched ({} bytes)", file.name, bytes.len());

    let lazer = item.play.is_lazer();
    let chart_file = if lazer {
        item.play.chart_file.clone().map(PathBuf::from).filter(|f| f.exists())
    } else {
        let hint = item.play.chart_file.clone().map(PathBuf::from);
        find_chart(b, &item.play.beatmap_md5, hint, item.play.set.as_i64(), item.play.title.as_str().map(String::from)).await?
    };
    let Some(chart_file) = chart_file else {
        let msg = if lazer { "Couldn't find lazer's copy of this chart." } else { "No .osu in Songs hashes to this chart's MD5." };
        update(b, id, |i| {
            i.replay = Some(replay);
            if let Some(name) = &header.player_name {
                i.play.player_name = name.clone().into();
            }
        });
        queue::fail(b, id, "failed", "chart_not_found", msg);
        return Ok(());
    };
    let chart_bytes = crate::read_capped(&chart_file, crate::MAX_CHART_BYTES).await.map_err(|e| e.to_string())?;
    if md5_hex(&chart_bytes) != item.play.beatmap_md5 {
        queue::fail(b, id, "failed", "chart_changed", "The chart changed while it was being read.");
        return Ok(());
    }
    // the site refuses converts
    if !crate::beatmap::made_for_mania(&String::from_utf8_lossy(&chart_bytes)) {
        log!("drop (not a mania chart): {}", chart_file.file_name().unwrap_or_default().to_string_lossy());
        queue::remove(b, id);
        return Ok(());
    }
    let mut chart = keep_blob(b, &chart_bytes).await?;
    chart.md5 = Some(item.play.beatmap_md5.clone());
    chart.source = Some(chart_file.to_string_lossy().into_owned());
    log!("chart {} matched", chart_file.file_name().unwrap_or_default().to_string_lossy());

    // the reader's mods can be off, a lazer play's speed is only in the replay
    let parsed = osr::parse_replay(&bytes).ok();
    let mods = parsed.as_ref().map(|r| crate::analysis::replay_mods(r, lazer));
    // stable's results screen can be read off the wrong object and lazer's can come too late, the
    // replay has the real counts
    let accuracy = parsed.as_ref().and_then(|r| replay_accuracy(r, lazer));
    update(b, id, |i| {
        i.replay = Some(replay);
        if let Some(name) = &header.player_name {
            i.play.player_name = name.clone().into();
        }
        if let Some((names, rate)) = mods {
            i.play.mods = names;
            i.play.rate = rate;
        }
        let missing = i.play.accuracy.as_f64().is_none_or(|a| a <= 0.0);
        if let Some(acc) = accuracy.filter(|_| !lazer || missing) {
            i.play.accuracy = acc.into();
        }
        i.chart = Some(chart);
        i.phase = if i.practice {
            "practice".into()
        } else if i.kept {
            "kept".into()
        } else if i.binding.is_some() {
            "send".into()
        } else {
            "unbound".into()
        };
        if i.binding.is_none() && !i.practice && !i.kept {
            i.error = ItemError::new("not_connected", "Not connected when this play finished.");
        }
    });
    b.save_queue().await;
    b.broadcast();
    queue::wake_queue(b, 0);
    // spawned so sending isn't held up
    let (b2, id2) = (b.clone(), id.to_string());
    b.spawn(async move { crate::goals::on_play(&b2, &id2).await });
    Ok(())
}

pub(crate) fn replay_accuracy(r: &osr::Replay, lazer: bool) -> Option<f64> {
    use crate::judge::Mode;
    let [n300, n100, n50, geki, katu, miss] = r.counts;
    let counts = [0, geki, n300, katu, n100, n50, miss];
    let mode = if lazer { Mode::Lazer } else if r.mods & (1 << 29) != 0 { Mode::StableV2 } else { Mode::Stable };
    (counts.iter().sum::<u32>() > 0).then(|| crate::judge::accuracy(&counts, mode))
}

// the accuracy as stable counts it and as ScoreV2 does, whatever game it was played in, in millionths
// of a percent: whole numbers, so the same play is never better than itself
pub(crate) fn accuracies(r: &osr::Replay) -> [u32; 2] {
    use crate::judge::Mode;
    let [n300, n100, n50, geki, katu, miss] = r.counts;
    let counts = [0, geki, n300, katu, n100, n50, miss];
    [Mode::Stable, Mode::StableV2].map(|mode| (crate::judge::accuracy(&counts, mode) * 1e6).round() as u32)
}

fn update(b: &Arc<Bridge>, id: &str, f: impl FnOnce(&mut Item)) {
    if let Some(item) = b.st().queue.get_mut(id) {
        f(item);
    }
}

// the reader's path first, then the set folder, then everything. md5s cached by size+mtime
async fn find_chart(b: &Arc<Bridge>, md5: &str, hint: Option<PathBuf>, set: Option<i64>, title: Option<String>) -> Result<Option<PathBuf>, String> {
    let cached = b.st().chart_index.take();
    let index = match cached {
        Some(i) => i,
        None => crate::read_json_file(&b.env.chart_index_file).await.and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default(),
    };
    let songs = b.songs_dir();
    let md5 = md5.to_string();
    let (found, index, dirty) = tokio::task::spawn_blocking(move || search_songs(&songs, &md5, hint, set, title, index))
        .await
        .map_err(|e| e.to_string())??;
    if dirty {
        let v = serde_json::to_value(&index).unwrap_or_default();
        let _ = crate::write_json_file(&b.env.chart_index_file, &v).await;
    }
    b.st().chart_index = Some(index);
    Ok(found)
}

// where in Songs each of these maps is, by md5, in the folders that changed after `since`. Without it
// every .osu is read the first time, before the index has its md5
pub(crate) async fn find_charts(b: &Arc<Bridge>, wanted: HashSet<String>, since: Option<std::time::SystemTime>) -> HashMap<String, PathBuf> {
    if wanted.is_empty() {
        return HashMap::new();
    }
    let known = b.st().chart_index.clone();
    let mut index: HashMap<String, ChartEntry> = match known {
        Some(i) => i,
        None => crate::read_json_file(&b.env.chart_index_file).await.and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default(),
    };
    let songs = b.songs_dir();
    let walked = tokio::task::spawn_blocking(move || {
        let mut dirty = false;
        let mut found = HashMap::new();
        let indexed: Vec<PathBuf> = index.iter().filter(|(_, e)| wanted.contains(&e.md5)).map(|(f, _)| PathBuf::from(f)).collect();
        for file in indexed {
            let Ok(st) = std::fs::metadata(&file) else { continue };
            if let Some(md5) = cached_md5(&file, &st, &mut index, &mut dirty).filter(|m| wanted.contains(m)) {
                found.entry(md5).or_insert(file);
            }
        }
        let sets = std::fs::read_dir(&songs).into_iter().flatten().flatten();
        let recent = |e: &std::fs::DirEntry| since.is_none_or(|since| e.metadata().and_then(|m| m.modified()).is_ok_and(|at| at > since));
        for set in sets.filter(|e| recent(e) && e.path().is_dir()) {
            if found.len() == wanted.len() {
                break;
            }
            for e in std::fs::read_dir(set.path()).into_iter().flatten().flatten() {
                let file = e.path();
                if !file.extension().is_some_and(|x| x.eq_ignore_ascii_case("osu")) {
                    continue;
                }
                let Ok(st) = e.metadata() else { continue };
                if let Some(md5) = cached_md5(&file, &st, &mut index, &mut dirty).filter(|m| wanted.contains(m)) {
                    found.entry(md5).or_insert(file);
                }
            }
        }
        (found, index, dirty)
    })
    .await;
    let Ok((found, index, dirty)) = walked else { return HashMap::new() };
    if dirty {
        let v = serde_json::to_value(&index).unwrap_or_default();
        let _ = crate::write_json_file(&b.env.chart_index_file, &v).await;
        b.st().chart_index = Some(index);
    }
    found
}

type SearchResult = Result<(Option<PathBuf>, HashMap<String, ChartEntry>, bool), String>;

fn search_songs(songs: &Path, md5: &str, hint: Option<PathBuf>, set: Option<i64>, title: Option<String>, mut index: HashMap<String, ChartEntry>) -> SearchResult {
    let mut dirty = false;
    if let Some(hint) = hint {
        let hash = std::fs::metadata(&hint).ok().filter(|st| st.is_file()).and_then(|st| cached_md5(&hint, &st, &mut index, &mut dirty));
        if hash.as_deref() == Some(md5) {
            return Ok((Some(hint), index, dirty));
        }
    }
    let folders: Vec<String> = std::fs::read_dir(songs)
        .map_err(|e| format!("Cannot read {}: {e}", songs.display()))?
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    let label = title.clone().unwrap_or_else(|| md5.to_string());
    let mut preferred: Vec<&String> = vec![];
    if let Some(set) = set.filter(|s| *s > 0) {
        let prefix = format!("{set} ");
        preferred.extend(folders.iter().filter(|f| f.starts_with(&prefix) || **f == set.to_string()));
    }
    if let Some(title) = title.map(|t| t.to_lowercase()) {
        let more: Vec<&String> = folders.iter().filter(|f| f.to_lowercase().contains(&title) && !preferred.contains(f)).collect();
        preferred.extend(more);
    }
    for folder in &preferred {
        if let Some(file) = search_folder(&songs.join(folder), md5, &mut index, &mut dirty) {
            return Ok((Some(file), index, dirty));
        }
    }
    // slow on a big Songs folder the first time, before the index has its md5s
    log!("{label}: chart not where expected, looking through all of Songs");
    let started = std::time::Instant::now();
    let mut found = None;
    for folder in folders.iter().filter(|f| !preferred.contains(f)) {
        found = search_folder(&songs.join(folder), md5, &mut index, &mut dirty);
        if found.is_some() {
            break;
        }
    }
    log!("{label}: {} after {:.1}s", if found.is_some() { "found" } else { "not in Songs" }, started.elapsed().as_secs_f64());
    Ok((found, index, dirty))
}

fn search_folder(dir: &Path, md5: &str, index: &mut HashMap<String, ChartEntry>, dirty: &mut bool) -> Option<PathBuf> {
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        if !e.file_type().is_ok_and(|t| t.is_file()) || !e.file_name().to_string_lossy().to_lowercase().ends_with(".osu") {
            continue;
        }
        let file = e.path();
        let Ok(st) = e.metadata() else { continue };
        if cached_md5(&file, &st, index, dirty).as_deref() == Some(md5) {
            return Some(file);
        }
    }
    None
}

fn cached_md5(file: &Path, st: &std::fs::Metadata, index: &mut HashMap<String, ChartEntry>, dirty: &mut bool) -> Option<String> {
    let key = file.to_string_lossy().into_owned();
    let (size, mtime) = (st.len(), mtime_ms(st));
    if let Some(c) = index.get(&key).filter(|c| c.size == size && (c.mtime_ms - mtime).abs() < 1.0) {
        return Some(c.md5.clone());
    }
    let bytes = crate::read_capped_sync(file, crate::MAX_CHART_BYTES).ok()?;
    let h = md5_hex(&bytes);
    index.insert(key, ChartEntry { size, mtime_ms: mtime, md5: h.clone() });
    *dirty = true;
    Some(h)
}

// keep a copy so retries send the exact same bytes
pub(crate) async fn keep_blob(b: &Bridge, bytes: &[u8]) -> Result<Blob, String> {
    let digest = sha256_hex(bytes);
    let file = b.env.blob_dir.join(&digest);
    crate::create_private_dir(&b.env.blob_dir).await.map_err(|e| e.to_string())?;
    // whole or not there, a half-written one would be kept for good
    if !file.exists() {
        // two uploads can keep the same map at once
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let tmp = file.with_extension(format!("{}.tmp", NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        let written = match crate::write_private(&tmp, bytes).await {
            Ok(()) => tokio::fs::rename(&tmp, &file).await,
            Err(e) => Err(e),
        };
        if let Err(e) = written {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(e.to_string());
        }
    }
    Ok(Blob {
        sha256: digest,
        byte_length: bytes.len() as u64,
        file: file.to_string_lossy().into_owned(),
        md5: None,
        source: None,
        played_at: None,
    })
}

pub(crate) async fn read_blob(b: &Bridge, blob: &Blob) -> Result<Vec<u8>, String> {
    // by hash, the stored path can point at an old data folder
    let bytes = crate::read_capped(&b.env.blob_dir.join(&blob.sha256), crate::MAX_REPLAY_BYTES).await.map_err(|e| e.to_string())?;
    if sha256_hex(&bytes) != blob.sha256 {
        return Err("The stored copy no longer matches its hash.".into());
    }
    Ok(bytes)
}

pub(crate) fn image_type(file: &Path) -> Option<&'static str> {
    match file.extension()?.to_string_lossy().to_lowercase().as_str() {
        "jpg" | "jpeg" => Some("image/jpeg"),
        "png" => Some("image/png"),
        "bmp" => Some("image/bmp"),
        _ => None,
    }
}

pub(crate) fn sniff_image(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]) {
        Some("image/png")
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"BM") {
        Some("image/bmp")
    } else {
        None
    }
}

const SMALL_COVER: (u32, u32) = (216, 150);
// a page of covers would otherwise take every core at once
static SHRINKING: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);

// for a list of covers: the page is held up by whole backgrounds, each click drew them scaled down again.
// None for one that can't be read
pub(crate) async fn small_cover(bytes: bytes::Bytes) -> Option<Vec<u8>> {
    let _turn = SHRINKING.acquire().await.ok()?;
    tokio::task::spawn_blocking(move || shrink(&bytes)).await.ok()?
}

fn shrink(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(256 << 20);
    reader.limits(limits);
    let whole = reader.decode().ok()?;
    let (w, h) = SMALL_COVER;
    // quickly to about twice the size, then smoothly
    let fit = (w * 2).max(whole.width() * h * 2 / whole.height().max(1));
    let near = if whole.width() > fit { whole.thumbnail(fit, u32::MAX) } else { whole };
    let small = near.resize_to_fill(w, h, image::imageops::FilterType::Triangle).to_rgb8();
    let mut out = vec![];
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 88).encode_image(&small).ok()?;
    Some(out)
}

fn inside(root: &Path, file: &Path) -> bool {
    match (std::fs::canonicalize(root), std::fs::canonicalize(file)) {
        (Ok(r), Ok(f)) => f.starts_with(&r) && f != r,
        _ => false,
    }
}

fn no_dots(rel: &str) -> bool {
    !rel.replace('\\', "/").split('/').any(|p| p == "..")
}

// the map selected in osu!'s background
pub(crate) fn selected_cover(b: &Arc<Bridge>) -> Option<PathBuf> {
    let cover = b.st().reader.map_cover.clone()?;
    if cover.lazer == Some(true) {
        return lazer_cover(b, &cover);
    }
    let songs = &b.songs_dir();
    found_image(songs, songs.join(cover.folder?.replace('\\', "/")).join(&cover.file))
}

fn lazer_cover(b: &Arc<Bridge>, cover: &Cover) -> Option<PathBuf> {
    let root = b.st().reader.lazer_files_dir.clone();
    let file = root.join(&cover.file);
    (no_dots(&cover.file) && inside(&root, &file)).then_some(file)
}

pub(crate) async fn cover_file(b: &Arc<Bridge>, item: &Item) -> Option<PathBuf> {
    if let Some(cover) = item.play.cover.as_ref().filter(|c| c.lazer == Some(true)) {
        return lazer_cover(b, cover);
    }
    if item.play.etterna.is_some() {
        let chart = PathBuf::from(item.play.chart_file.clone()?);
        return tokio::task::spawn_blocking(move || crate::etterna::background(&chart)).await.ok().flatten();
    }
    let songs = &b.songs_dir();
    let named = item.play.cover.as_ref().and_then(|c| Some(songs.join(c.folder.as_ref()?.replace('\\', "/")).join(&c.file)));
    if let Some(found) = named.and_then(|want| found_image(songs, want)) {
        return Some(found);
    }
    // lazer's chart sits alone in files/, its background isn't next to it
    let source = item.chart.as_ref().and_then(|c| c.source.clone()).filter(|_| !item.play.is_lazer())?;
    chart_cover(b, Path::new(&source)).await
}

pub(crate) async fn chart_cover(b: &Arc<Bridge>, chart: &Path) -> Option<PathBuf> {
    let bytes = crate::read_capped(chart, crate::MAX_CHART_BYTES).await.ok()?;
    let bg = events_background(&String::from_utf8_lossy(&bytes))?;
    found_image(&b.songs_dir(), chart.parent()?.join(bg.replace('\\', "/")))
}

fn found_image(songs: &Path, want: PathBuf) -> Option<PathBuf> {
    if !no_dots(&want.to_string_lossy()) || image_type(&want).is_none() {
        return None;
    }
    if want.exists() {
        return inside(songs, &want).then_some(want);
    }
    // .osu files written on windows don't care about case
    let (dir, name) = (want.parent()?, want.file_name()?);
    let lower = name.to_string_lossy().to_lowercase();
    std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).find(|p| {
        p.file_name().is_some_and(|n| n.to_string_lossy().to_lowercase() == lower) && inside(songs, p)
    })
}

// 0,0,"bg.jpg" under [Events]
fn events_background(text: &str) -> Option<String> {
    let mut in_events = false;
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        if line.starts_with('[') {
            in_events = in_events || line == "[Events]";
            continue;
        }
        if in_events {
            if let Some(rest) = line.strip_prefix("0,0,\"") {
                if let Some(end) = rest.find('"') {
                    return Some(rest[..end].to_string());
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{closest_replay, md5_hex, replay_accuracy, search_songs, Fresh};
    use crate::types::Item;

    const MD5: &str = "0123456789abcdef0123456789abcdef";

    fn play(id: &str, at: i64) -> Item {
        serde_json::from_value(serde_json::json!({
            "id": id, "capturedAt": "", "phase": "waiting_replay", "detectedAtMs": at, "play": { "beatmapMd5": MD5 },
        }))
        .unwrap()
    }

    fn file(at: i64) -> Fresh {
        Fresh { name: format!("{MD5}-{at}.osr"), path: None, md5: MD5.into(), at, played_at: None, seen_at: 0 }
    }

    #[test]
    fn covers_made_small() {
        // red sides that are cut off, and a green middle
        let wide = image::RgbaImage::from_fn(1600, 500, |x, _| image::Rgba(if (400..1200).contains(&x) { [0, 200, 0, 255] } else { [200, 0, 0, 255] }));
        let mut png = vec![];
        image::DynamicImage::from(wide).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let small = image::load_from_memory(&super::shrink(&png).unwrap()).unwrap().to_rgb8();
        assert_eq!(small.dimensions(), super::SMALL_COVER);
        assert!([(3, 3), (108, 75), (212, 146)].iter().all(|&(x, y)| small.get_pixel(x, y)[1] > 150 && small.get_pixel(x, y)[0] < 60));
        assert!(super::shrink(b"BM not an image").is_none());
    }

    #[test]
    fn retries_keep_their_own_replay() {
        let (a, b) = (play("a", 100_000), play("b", 190_000));
        // listed in the wrong order
        let pool = [file(190_500), file(100_400)];
        assert_eq!(closest_replay(&pool, &a, [&b].into_iter()), Some(1));
        assert_eq!(closest_replay(&pool, &b, [&a].into_iter()), Some(0));
        // only b's is there yet, a waits for its own
        let pool = [file(190_500)];
        assert_eq!(closest_replay(&pool, &a, [&b].into_iter()), None);
        assert_eq!(closest_replay(&pool, &b, [&a].into_iter()), Some(0));
    }

    #[test]
    fn lazer_play_skips_a_later_attempts_replay() {
        let lazer = |id: &str, at: i64| {
            let mut i = play(id, at);
            i.play.client = Some("lazer".into());
            i
        };
        // torii's finish is seen as its results close, after the replay is written
        let ghost = lazer("ghost", 100_000);
        let later = Fresh { played_at: Some(250_000), ..file(250_400) };
        assert_eq!(closest_replay(std::slice::from_ref(&later), &ghost, [].into_iter()), None);
        let real = lazer("real", 270_000);
        assert_eq!(closest_replay(std::slice::from_ref(&later), &real, [&ghost].into_iter()), Some(0));
        // no date read, as before
        let undated = file(250_400);
        assert_eq!(closest_replay(std::slice::from_ref(&undated), &ghost, [].into_iter()), Some(0));
    }

    #[test]
    fn chart_found_outside_its_folder() {
        let songs = std::env::temp_dir().join(format!("hashi-songs-{}", uuid::Uuid::new_v4()));
        for (dir, text) in [("1 A - Pack", "other"), ("odd name", "the chart")] {
            std::fs::create_dir_all(songs.join(dir)).unwrap();
            std::fs::write(songs.join(dir).join("x.osu"), text).unwrap();
        }
        let md5 = md5_hex(b"the chart");
        let want = songs.join("odd name").join("x.osu");
        // the reader's path, the folder name doesn't matter
        let (found, index, _) = search_songs(&songs, &md5, Some(want.clone()), Some(1), Some("Pack".into()), Default::default()).unwrap();
        assert_eq!(found.as_ref(), Some(&want));
        assert_eq!(index.len(), 1);
        // a stale path, and the set and title folders miss, so it looks through everything
        let stale = songs.join("1 A - Pack").join("x.osu");
        let (found, _, _) = search_songs(&songs, &md5, Some(stale), Some(1), Some("Pack".into()), index).unwrap();
        assert_eq!(found, Some(want));
        std::fs::remove_dir_all(&songs).unwrap();
    }

    #[test]
    fn accuracy_comes_from_the_replay_counts() {
        let replay = |mods| crate::osr::Replay { mode: 3, lazer_file: false, online_id: None, mods, counts: [246, 3, 0, 769, 27, 2], rows: vec![], lazer: None };
        assert!((replay_accuracy(&replay(0), false).unwrap() - 98.7584).abs() < 1e-4);
        let v2 = replay_accuracy(&replay(1 << 29), false).unwrap();
        assert!(v2 < replay_accuracy(&replay(0), false).unwrap());
        assert_eq!(replay_accuracy(&replay(0), true), Some(v2));
        assert_eq!(replay_accuracy(&crate::osr::Replay { mode: 3, lazer_file: false, online_id: None, mods: 0, counts: [0; 6], rows: vec![], lazer: None }, false), None);
    }
}
