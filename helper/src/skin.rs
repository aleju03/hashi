use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

use crate::Bridge;

#[derive(Clone)]
pub(crate) struct Found {
    pub dir: PathBuf,
    pub name: String,
    pub client: &'static str,
    // read out of lazer's database into Hashi's own folder
    pub stored: bool,
}

// lazer's skin editor's "Edit externally" copies the skin to the temp folder under its hash, and
// takes the folder back in when that's finished. A lazer that closed without finishing leaves its
// folder behind, so only one made since this lazer started counts
fn lazer_mount(lazer: &Path) -> Option<PathBuf> {
    let started = lazer_started(lazer)?;
    let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
    for entry in std::fs::read_dir(std::env::temp_dir()).ok()?.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.len() != 64 || !name.bytes().all(|c| c.is_ascii_hexdigit()) {
            continue;
        }
        let dir = entry.path();
        if !has_file(&dir, "skin.ini") && !has_file(&dir, "skininfo.json") {
            continue;
        }
        let at = entry.metadata().and_then(|m| m.created().or_else(|_| m.modified())).unwrap_or(std::time::UNIX_EPOCH);
        if at >= started && best.as_ref().is_none_or(|(t, _)| at > *t) {
            best = Some((at, dir));
        }
    }
    best.map(|(_, d)| d)
}

// each run of lazer starts its logs under the unix time it started at
fn lazer_started(lazer: &Path) -> Option<std::time::SystemTime> {
    let secs = std::fs::read_dir(lazer.join("logs"))
        .ok()?
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.strip_suffix(".runtime.log")?.parse::<u64>().ok())
        .max()?;
    Some(std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs))
}

fn has_file(dir: &Path, name: &str) -> bool {
    std::fs::read_dir(dir).is_ok_and(|mut it| it.any(|e| e.is_ok_and(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(name))))
}

fn ini_name(dir: &Path) -> Option<String> {
    let file = std::fs::read_dir(dir).ok()?.flatten().find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case("skin.ini"))?;
    let text = String::from_utf8_lossy(&std::fs::read(file.path()).ok()?).into_owned();
    text.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        (k.trim().eq_ignore_ascii_case("name")).then(|| v.trim().to_string()).filter(|v| !v.is_empty())
    })
}

// with osu! closed the reader reports nothing, stable keeps its settings in osu!.<user>.cfg
pub(crate) fn cfg_text(game: &Path) -> Option<String> {
    let cfg = std::fs::read_dir(game)
        .ok()?
        .flatten()
        .filter(|e| {
            let n = e.file_name().to_string_lossy().to_ascii_lowercase();
            n.starts_with("osu!.") && n.ends_with(".cfg") && n != "osu!.cfg"
        })
        .max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok())?;
    Some(String::from_utf8_lossy(&std::fs::read(cfg.path()).ok()?).into_owned())
}

pub(crate) fn cfg_value(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|l| {
        let (k, v) = l.split_once('=')?;
        (k.trim() == key).then(|| v.trim().to_string()).filter(|v| !v.is_empty())
    })
}

fn cfg_skin(game: &Path) -> Option<String> {
    cfg_value(&cfg_text(game)?, "Skin")
}

// the size it was last set to, for when osu! is closed
fn cfg_size(game: &Path) -> Option<GameSize> {
    let text = cfg_text(game)?;
    let n = |k: &str| cfg_value(&text, k).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
    if cfg_value(&text, "Fullscreen").as_deref() == Some("1") {
        return Some(pixels(n("WidthFullscreen"), n("HeightFullscreen")).unwrap_or(GameSize::Screen));
    }
    pixels(n("Width"), n("Height"))
}

// the skin page editing for Etterna: the skin Etterna is set up from, whose edits go only into Etterna
static FOR_ETTERNA: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) fn for_etterna() -> bool {
    FOR_ETTERNA.load(std::sync::atomic::Ordering::Relaxed)
}

pub(crate) fn set_for_etterna(on: bool) {
    FOR_ETTERNA.store(on, std::sync::atomic::Ordering::Relaxed);
}

pub(crate) fn current(b: &Bridge) -> Result<Found, &'static str> {
    if for_etterna() {
        return crate::etterna::app::editing(b);
    }
    let (client, last, skin, game) = {
        let s = b.st();
        let last = s.reader.last_frame.as_ref().and_then(|f| f.get("client")?.as_str().map(str::to_string));
        (s.reader.client.clone(), last, s.reader.skin.clone(), s.reader.stable_dirs.as_ref().map(|(g, _)| g.clone()))
    };
    if client.as_deref() == Some("lazer") {
        let lazer = b.st().reader.lazer_files_dir.parent().map(Path::to_path_buf);
        if let Some(dir) = lazer.as_deref().and_then(lazer_mount) {
            let name = ini_name(&dir).unwrap_or_else(|| "lazer skin".into());
            return Ok(Found { dir, name, client: "lazer", stored: false });
        }
        return lazer_stored(b);
    }
    // with osu! closed, the skin of the one played last
    if client.is_none() && last.as_deref() == Some("lazer") {
        if let Ok(found) = lazer_stored(b) {
            return Ok(found);
        }
    }
    let game = game.unwrap_or_else(|| b.env.osu_dir.clone());
    let stable = match skin.or_else(|| cfg_skin(&game)).filter(|s| !s.trim_matches('.').is_empty()) {
        Some(skin) if game.join("Skins").join(&skin).is_dir() => return Ok(Found { dir: game.join("Skins").join(&skin), name: skin, client: "stable", stored: false }),
        Some(_) => "missing",
        None => "unknown",
    };
    lazer_stored(b).map_err(|_| stable)
}

// with every skin's name, for naming a copy
struct Stored {
    key: (uuid::Uuid, Option<std::time::SystemTime>),
    found: Found,
    names: Vec<String>,
}

static STORED: Mutex<Option<Stored>> = Mutex::new(None);

// a write to lazer's database doesn't always move its file's modified time, so a save says it
pub(crate) fn forget_stored() {
    *STORED.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

// the skin lazer is set to, out of its database into a folder of links to lazer's own files
fn lazer_stored(b: &Bridge) -> Result<Found, &'static str> {
    let files = b.st().reader.lazer_files_dir.clone();
    let root = files.parent().ok_or("lazer")?;
    let id = lazer_skin_id(root).ok_or("lazer")?;
    let realm = root.join("client.realm");
    let key = (id, std::fs::metadata(&realm).and_then(|m| m.modified()).ok());
    let mut cache = STORED.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(c) = cache.as_ref().filter(|c| c.key == key && c.found.dir.is_dir()) {
        return Ok(c.found.clone());
    }
    // lazer may be mid-write, a second read usually lands after it
    let (skin, names) = (0..3)
        .find_map(|_| {
            let r = crate::realm::Realm::open(std::fs::read(&realm).ok()?)?;
            Some((crate::realm::lazer_skin(&r, id)?, crate::realm::skin_names(&r)?))
        })
        .ok_or("lazer")?;
    if skin.files.is_empty() {
        return Err("builtin");
    }
    let dir = mirror(&b.env.data_dir.join("lazer skins"), &files, id, &skin.files).ok_or("lazer")?;
    let found = Found { dir, name: skin.name, client: "lazer", stored: true };
    *cache = Some(Stored { key, found: found.clone(), names });
    Ok(found)
}

// a name for a copy of the skin that no lazer skin has yet: "name (Hashi)", then "(Hashi 2)" and on
fn new_name(found: &Found) -> String {
    let taken = STORED.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|c| c.names.clone()).unwrap_or_default();
    // a copy of a copy is numbered from the original's name
    let base = found
        .name
        .strip_suffix(')')
        .and_then(|rest| rest.rfind(" (Hashi").map(|i| (i, &rest[i + 7..])))
        .filter(|(_, n)| n.is_empty() || n.strip_prefix(' ').is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit())))
        .map_or(found.name.as_str(), |(i, _)| &found.name[..i]);
    (1..)
        .map(|n| if n == 1 { format!("{base} (Hashi)") } else { format!("{base} (Hashi {n})") })
        .find(|n| !taken.contains(n))
        .unwrap_or_default()
}

pub(crate) fn apply_as_new(b: &Bridge, found: &Found, keys: usize, edits: &str, name: &str) -> Result<Value, String> {
    let name = match name.trim() {
        "" => new_name(found),
        n => n.to_string(),
    };
    let file = crate::skin_render::pack(&found.dir, keys, edits, &name, &std::env::temp_dir().join("hashi lazer skin"))?;
    crate::practice::open_in_osu(b, true, &file);
    Ok(json!({ "name": name }))
}

pub(crate) fn lazer_skin_id(root: &Path) -> Option<uuid::Uuid> {
    let ini = if crate::lazer::is_torii(root) { "torii.ini" } else { "game.ini" };
    let text = std::fs::read_to_string(root.join(ini)).ok()?;
    text.lines().find_map(|l| {
        let (k, v) = l.split_once('=')?;
        (k.trim() == "Skin").then(|| v.trim().parse().ok()).flatten()
    })
}

// lazer keeps each file under its hash; the skin's folder is rebuilt from hard links, or copies
// where links can't be made, and named for its contents so a changed skin gets a new one
pub(crate) fn mirror(base: &Path, files: &Path, id: uuid::Uuid, list: &[(String, String)]) -> Option<PathBuf> {
    use sha2::Digest;
    let mut h = sha2::Sha256::new();
    for (name, hash) in list {
        h.update(name.as_bytes());
        h.update([0]);
        h.update(hash.as_bytes());
        h.update([0]);
    }
    let tag: String = h.finalize()[..6].iter().map(|b| format!("{b:02x}")).collect();
    let dir = base.join(format!("{id}-{tag}"));
    // a copy made while lazer was still writing the skin's files keeps what it had then, so it's only
    // used again while every file is as big as lazer's
    let from = |hash: &str| files.join(&hash[..1]).join(&hash[..2]).join(hash);
    // the files taken: a name with no way out of the folder, and a hash lazer could have
    let parts = |name: &str, hash: &str| {
        let parts: Vec<String> = name.split(['/', '\\']).filter(|p| !p.is_empty()).map(String::from).collect();
        let bad = parts.is_empty() || parts.iter().any(|p| p == "." || p == ".." || p.contains(':')) || hash.len() < 2 || !hash.is_ascii();
        (!bad).then_some(parts)
    };
    let intact = || {
        list.iter().all(|(name, hash)| {
            let Some(parts) = parts(name, hash) else { return true };
            let theirs = std::fs::metadata(from(hash)).map(|m| m.len());
            let ours = std::fs::metadata(parts.iter().fold(dir.clone(), |d, p| d.join(p))).map(|m| m.len());
            theirs.is_err() || theirs.ok() == ours.ok()
        })
    };
    if dir.is_dir() && intact() {
        return Some(dir);
    }
    let part = base.join(format!("{id}-{tag}.part"));
    let _ = std::fs::remove_dir_all(&part);
    for (name, hash) in list {
        let Some(parts) = parts(name, hash) else { continue };
        let to = parts.iter().fold(part.clone(), |d, p| d.join(p));
        std::fs::create_dir_all(to.parent()?).ok()?;
        let from = from(hash);
        if std::fs::hard_link(&from, &to).is_err() {
            let _ = std::fs::copy(&from, &to);
        }
    }
    for e in std::fs::read_dir(base).ok()?.flatten() {
        if e.path() != part {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
    std::fs::rename(&part, &dir).ok()?;
    Some(dir)
}

pub(crate) fn info(b: &Bridge) -> Value {
    match current(b) {
        Ok(f) if for_etterna() => json!({
            "found": true,
            "etterna": true,
            "name": f.name,
            "client": f.client,
            "edited": crate::etterna::app::edited(b),
            "stored": false,
            "saves": true,
            "unreadable": [],
            "folder": f.dir.to_string_lossy(),
        }),
        Ok(f) => json!({
            "found": true,
            "name": f.name,
            "client": f.client,
            "edited": crate::skin_render::edited(&f.dir),
            "stored": f.stored,
            // straight into lazer's database, without Edit externally
            "saves": !f.stored || crate::lazer::can_save(),
            "unreadable": if f.client == "lazer" { crate::skin_render::tiffs(&f.dir) } else { vec![] },
            "newName": f.stored.then(|| new_name(&f)),
            // changes when Edit externally starts or ends
            "folder": f.dir.to_string_lossy(),
            // only with a window to open it in
            "gameSize": b.opts.on_window.as_ref().and_then(|_| game_size(b)).map(|g| match g {
                GameSize::Pixels(w, h) => json!({ "width": w, "height": h }),
                GameSize::Screen => json!("screen"),
            }),
        }),
        Err(why) => json!({ "found": false, "why": why }),
    }
}

#[derive(Debug, PartialEq)]
pub(crate) enum GameSize {
    Pixels(u32, u32),
    // fullscreen at the screen's own size, or lazer's borderless
    Screen,
}

// the size osu! draws at: lazer's framework.ini says, stable's settings come through the reader
pub(crate) fn game_size(b: &Bridge) -> Option<GameSize> {
    let (lazer, lazer_dir, resolution, game) = {
        let s = b.st();
        let frame = s.reader.last_frame.as_ref();
        let lazer = s.reader.client.as_deref() == Some("lazer") || frame.and_then(|f| f.get("client")).and_then(Value::as_str) == Some("lazer");
        let game = s.reader.stable_dirs.as_ref().map(|(g, _)| g.clone()).unwrap_or_else(|| b.env.osu_dir.clone());
        (lazer, s.reader.lazer_files_dir.parent().map(Path::to_path_buf), frame.and_then(|f| f.pointer("/settings/resolution")).cloned(), game)
    };
    if let Some(size) = tiled_size() {
        return Some(size);
    }
    if lazer {
        if let Some(size) = lazer_dir.and_then(|d| std::fs::read_to_string(d.join("framework.ini")).ok()).and_then(|t| lazer_size(&t)) {
            return size;
        }
    }
    let Some(r) = resolution else { return (!lazer).then(|| cfg_size(&game)).flatten() };
    let n = |k: &str| r.get(k).and_then(Value::as_f64).unwrap_or(0.0);
    if r.get("fullscreen").and_then(Value::as_bool) == Some(true) {
        return Some(pixels(n("widthFullscreen"), n("heightFullscreen")).unwrap_or(GameSize::Screen));
    }
    pixels(n("width"), n("height"))
}

fn pixels(w: f64, h: f64) -> Option<GameSize> {
    ((320.0..=16384.0).contains(&w) && (240.0..=16384.0).contains(&h)).then_some(GameSize::Pixels(w as u32, h as u32))
}

// from lazer's framework.ini, None when its WindowMode isn't one this knows
fn lazer_size(text: &str) -> Option<Option<GameSize>> {
    let get = |key: &str| text.lines().find_map(|l| l.split_once('=').filter(|(k, _)| k.trim() == key).map(|(_, v)| v.trim().to_string()));
    let size = |key: &str| {
        let v = get(key)?;
        let (w, h) = v.split_once('x')?;
        let (w, h): (f64, f64) = (w.trim().parse().ok()?, h.trim().parse().ok()?);
        // osu!framework's default, which means the screen's own size
        if (w, h) == (9999.0, 9999.0) {
            return Some(GameSize::Screen);
        }
        pixels(w, h)
    };
    match get("WindowMode").as_deref() {
        Some("Windowed") => Some(size("WindowedSize")),
        Some("Fullscreen") => Some(Some(size("SizeFullscreen").unwrap_or(GameSize::Screen))),
        Some("Borderless") => Some(Some(GameSize::Screen)),
        _ => None,
    }
}

// a tiling window manager sizes osu!'s window itself, whatever its settings ask for: on Hyprland,
// the size it gave the window, in the screen's own pixels
fn tiled_size() -> Option<GameSize> {
    if !cfg!(target_os = "linux") || std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_none() {
        return None;
    }
    let ask = |what: &str| -> Option<Value> {
        let out = std::process::Command::new("hyprctl").args([what, "-j"]).stderr(std::process::Stdio::null()).output().ok()?;
        serde_json::from_slice(&out.stdout).ok()
    };
    let clients = ask("clients")?;
    let osu = clients.as_array()?.iter().find(|c| matches!(c.get("class").and_then(Value::as_str), Some("osu!" | "osu!.exe")))?;
    if osu.get("fullscreen").and_then(Value::as_u64).unwrap_or(0) > 0 {
        return Some(GameSize::Screen);
    }
    let monitors = ask("monitors")?;
    let on = osu.get("monitor").and_then(Value::as_i64);
    let scale = monitors.as_array()?.iter().find(|m| m.get("id").and_then(Value::as_i64) == on).and_then(|m| m.get("scale")?.as_f64()).unwrap_or(1.0);
    let size = osu.get("size")?.as_array()?;
    let (w, h) = ((size.first()?.as_f64()? * scale).round(), (size.get(1)?.as_f64()? * scale).round());
    ((320.0..=16384.0).contains(&w) && (240.0..=16384.0).contains(&h)).then_some(GameSize::Pixels(w as u32, h as u32))
}

// what the main window's skin page has on screen, for the game size window to follow
static LIVE: Mutex<Option<String>> = Mutex::new(None);

// LIVE plus the map selected in osu! with its mods, which the game size window reloads its notes by
pub(crate) fn live(b: &Bridge) -> Value {
    let mut v = LIVE.lock().unwrap_or_else(|e| e.into_inner()).as_deref().and_then(|s| serde_json::from_str(s).ok()).unwrap_or(Value::Null);
    if let Some(o) = v.as_object_mut() {
        let selected = selected_chart(b).map(|p| format!("{}|{}", p.display(), selected_mods(b).join("")));
        o.insert("selected".into(), json!(selected));
    }
    v
}

// the selected mods that change how notes are judged; the window plays the song at its own speed
fn judging_mods(mods: Vec<String>) -> Vec<String> {
    mods.into_iter().filter(|m| ["HR", "EZ", "CL", "V2", "SV2"].contains(&m.as_str())).collect()
}

fn selected_mods(b: &Bridge) -> Vec<String> {
    let s = b.st();
    let mods = s.reader.last_frame.as_ref().and_then(|raw| raw.pointer("/play/mods")).cloned().unwrap_or(Value::Null);
    judging_mods(crate::presence::mod_acronyms(&mods))
}

pub(crate) fn set_live(b: &Bridge, state: &str) -> bool {
    let Some(v) = serde_json::from_str::<Value>(state).ok().filter(Value::is_object) else { return false };
    let text = v.to_string();
    *LIVE.lock().unwrap_or_else(|e| e.into_inner()) = Some(text.clone());
    let _ = b.events.send(Arc::from(format!("event: skin\ndata: {text}\n\n")));
    true
}

// the game size window's status, passed on to the skin page
pub fn player_status(b: &Bridge, state: &str) -> bool {
    let Some(v) = serde_json::from_str::<Value>(state).ok().filter(Value::is_object) else { return false };
    let _ = b.events.send(Arc::from(format!("event: skin-player\ndata: {v}\n\n")));
    true
}

// the line that opens the game size window
pub(crate) fn window_line(b: &Bridge) -> Option<String> {
    Some(match game_size(b)? {
        GameSize::Pixels(w, h) => format!("skin-window {w}x{h}"),
        GameSize::Screen => "skin-window screen".into(),
    })
}

pub(crate) fn selected_chart(b: &Bridge) -> Option<PathBuf> {
    let s = b.st();
    let raw = s.reader.last_frame.as_ref()?;
    let file = raw.pointer("/files/beatmap").and_then(Value::as_str).filter(|f| !f.is_empty())?;
    if raw.get("client").and_then(Value::as_str) == Some("lazer") {
        return Some(s.reader.lazer_files_dir.join(file));
    }
    let folder = raw.pointer("/folders/beatmap").and_then(Value::as_str).filter(|f| !f.is_empty())?;
    Some(s.reader.stable_dirs.as_ref()?.1.join(folder.replace('\\', "/")).join(file))
}

// notes for the preview to play: [column, time, end or null] in the map's own milliseconds
// `etterna`: the skin's being edited for Etterna, so the selected map is the chart picked there
pub(crate) async fn chart(b: &std::sync::Arc<Bridge>, play: Option<&str>, etterna: bool) -> (u16, Value) {
    let mut replay = None;
    let mut mods = vec![];
    let bytes = match play {
        Some(id) => {
            let item = b.st().queue.items.iter().find(|i| i.id == id).cloned();
            let Some((chart, item)) = item.and_then(|i| Some((i.chart.clone()?, i))) else { return (404, json!({ "error": "That play has no chart here." })) };
            mods = judging_mods(crate::presence::split_mods(&item.play.mods));
            if let Some(r) = &item.replay {
                replay = crate::replays::read_blob(b, r).await.ok().map(|r| (r, item.play.is_lazer()));
            }
            crate::replays::read_blob(b, &chart).await.ok()
        }
        None if etterna => {
            let chart = {
                let s = b.st();
                let key = s.reader.etterna.as_ref().and_then(|e| e.pointer("/chart/key")).and_then(Value::as_str).map(String::from);
                s.reader.ett_chart.clone().filter(|c| Some(&c.key) == key.as_ref())
            };
            match chart {
                Some(c) => Some(c.osu.clone().into_bytes()),
                None => return (404, json!({ "error": "No chart is selected in Etterna." })),
            }
        }
        None => match selected_chart(b) {
            Some(path) => {
                mods = selected_mods(b);
                tokio::fs::read(path).await.ok()
            }
            None => return (404, json!({ "error": "No map is selected in osu!." })),
        },
    };
    let Some(bytes) = bytes else { return (404, json!({ "error": "Couldn't read the map." })) };
    let text = String::from_utf8_lossy(&bytes);
    let chart = match crate::beatmap::parse_chart(&text) {
        Ok(c) if (1..=10).contains(&c.keys) && !c.notes.is_empty() => c,
        Ok(_) => return (422, json!({ "error": "The preview plays 1K to 10K maps." })),
        Err(_) => return (422, json!({ "error": "That isn't a mania map." })),
    };
    let meta = |k: &str| text.lines().find_map(|l| l.trim().strip_prefix(k)).map(|v| v.trim().to_string());
    // a play's notes as it was played: Inverse, Hold Off, Mirror and Random change them
    let played = match replay {
        Some((replay, lazer)) => {
            let chart_bytes = bytes.clone();
            tokio::task::spawn_blocking(move || crate::analysis::judge_play(&replay, &chart_bytes, lazer).ok().map(|j| j.notes)).await.ok().flatten()
        }
        None => None,
    };
    let list = played.as_deref().unwrap_or(&chart.notes);
    let notes: Vec<Value> = list.iter().map(|n| json!([n.column, n.time, if n.is_hold { json!(n.end_time) } else { Value::Null }])).collect();
    let md5 = crate::replays::md5_hex(&bytes);
    let id = match play {
        Some(p) => format!("{md5}-{p}"),
        None => md5.clone(),
    };
    let song = play.is_none().then(|| crate::practice::selected_audio(b, &md5)).flatten();
    let client = b.st().reader.client.clone();
    (200, json!({ "keys": chart.keys, "od": chart.od, "title": meta("Title:"), "version": meta("Version:"), "notes": notes, "id": id, "song": song, "client": client, "mods": mods }))
}

// each play's long note releases as (column, ms late), judging a replay takes a moment
static RELEASES: Mutex<Vec<(String, Releases)>> = Mutex::new(Vec::new());
type Releases = Arc<Vec<(usize, f64)>>;

async fn releases(b: &Arc<Bridge>, item: &crate::types::Item) -> Releases {
    if let Some((_, r)) = RELEASES.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(id, _)| *id == item.id) {
        return r.clone();
    }
    let (Some(replay), Some(chart)) = (&item.replay, &item.chart) else { return Arc::default() };
    let (Ok(replay), Ok(chart)) = (crate::replays::read_blob(b, replay).await, crate::replays::read_blob(b, chart).await) else { return Arc::default() };
    let lazer = item.play.is_lazer();
    let judged = tokio::task::spawn_blocking(move || {
        let j = crate::analysis::judge_play(&replay, &chart, lazer).ok()?;
        if j.mods.iter().any(|m| m == "NR") {
            return Some(vec![]);
        }
        // the same offsets the analysis reports: real milliseconds, late positive
        Some(j.notes.iter().zip(&j.states).filter(|(n, s)| n.is_hold && s.pressed).filter_map(|(n, s)| Some((n.column, s.release? / j.rate))).collect())
    })
    .await;
    let r = Arc::new(judged.ok().flatten().unwrap_or_default());
    let mut cache = RELEASES.lock().unwrap_or_else(|e| e.into_inner());
    if cache.len() >= 64 {
        cache.remove(0);
    }
    cache.push((item.id.clone(), r.clone()));
    r
}

// how the latest plays at this key count let go of long notes, or one play's when asked for
pub(crate) async fn timing(b: &Arc<Bridge>, keys: usize, play: Option<&str>) -> Value {
    let items: Vec<crate::types::Item> = {
        let s = b.st();
        let fits = |i: &&crate::types::Item| i.replay.is_some() && i.chart.is_some() && i.play.keys.as_f64().map(|k| k.round() as usize) == Some(keys);
        match play.and_then(|id| s.queue.items.iter().find(|i| i.id == id)).filter(fits) {
            Some(i) => vec![i.clone()],
            None => {
                let mut all: Vec<_> = s.queue.items.iter().filter(fits).cloned().collect();
                all.sort_by(|a, b| b.captured_at.cmp(&a.captured_at));
                all.truncate(10);
                all
            }
        }
    };
    let own = play.is_some_and(|id| items.len() == 1 && items[0].id == id);
    let mut all = vec![];
    let mut plays = 0;
    for item in &items {
        let r = releases(b, item).await;
        plays += usize::from(!r.is_empty());
        all.extend(r.iter().copied());
    }
    let mean = |v: &[f64]| (!v.is_empty()).then(|| (v.iter().sum::<f64>() / v.len() as f64 * 10.0).round() / 10.0);
    let columns: Vec<Value> = (0..keys)
        .map(|c| {
            let v: Vec<f64> = all.iter().filter(|(col, _)| *col == c).map(|(_, r)| *r).collect();
            json!({ "n": v.len(), "mean": mean(&v) })
        })
        .collect();
    let every: Vec<f64> = all.iter().map(|(_, r)| *r).collect();
    json!({ "plays": plays, "fromPlay": own, "n": every.len(), "mean": mean(&every), "columns": columns })
}

#[cfg(test)]
mod tests {
    use super::{lazer_size, GameSize};

    #[test]
    fn lazer_fullscreen_default_is_the_screen() {
        assert_eq!(lazer_size("WindowMode = Fullscreen\nSizeFullscreen = 9999x9999\n"), Some(Some(GameSize::Screen)));
        assert_eq!(lazer_size("WindowMode = Fullscreen\nSizeFullscreen = 2560x1440\n"), Some(Some(GameSize::Pixels(2560, 1440))));
        assert_eq!(lazer_size("WindowMode = Windowed\nWindowedSize = 1280x720\n"), Some(Some(GameSize::Pixels(1280, 720))));
        assert_eq!(lazer_size("WindowMode = Borderless\n"), Some(Some(GameSize::Screen)));
        assert_eq!(lazer_size("Renderer = Automatic\n"), None);
    }
}
