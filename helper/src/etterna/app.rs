// the Etterna page: the osu! skin and speed Etterna is set up from, and setting it all up again when
// Etterna closed before it took the last change

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::keys;
use crate::realm::Realm;
use crate::Bridge;

#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct Choice {
    // "stable:<folder>" or "lazer:<id>"
    pub skin: String,
    pub speed: f64,
    // the skin page's edits for Etterna only, by keymode: { "4": { edits: <the edits' json>, state: <the page's own> } }.
    // the osu! skin itself is never changed
    #[serde(default)]
    pub edits: std::collections::BTreeMap<String, Value>,
}

fn choice_file(b: &Bridge) -> PathBuf {
    b.env.data_dir.join("etterna.json")
}

// the osu! keys last given to Etterna: keys aren't the skin's, so a new skin leaves them be, and any
// changed in Etterna since stay changed until osu!'s change
fn keys_file(b: &Bridge) -> PathBuf {
    b.env.data_dir.join("etterna keys.txt")
}

fn saved(b: &Bridge) -> Option<Choice> {
    serde_json::from_slice(&std::fs::read(choice_file(b)).ok()?).ok()
}

fn stable_game(b: &Bridge) -> PathBuf {
    b.st().reader.stable_dirs.as_ref().map(|(g, _)| g.clone()).unwrap_or_else(|| b.env.osu_dir.clone())
}

fn lazer_files(b: &Bridge) -> PathBuf {
    b.st().reader.lazer_files_dir.clone()
}

// lazer may be mid-write, a second read usually lands after it
fn realm(files: &Path) -> Option<Realm> {
    let file = files.parent()?.join("client.realm");
    (0..3).find_map(|_| Realm::open(std::fs::read(&file).ok()?))
}

fn stable_skins(game: &Path) -> Vec<String> {
    let mut out: Vec<String> = std::fs::read_dir(game.join("Skins"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !n.starts_with('.'))
        .collect();
    out.sort_by_key(|n| n.to_lowercase());
    out
}

pub(crate) fn info(b: &Bridge) -> Value {
    let Some(root) = super::locate() else { return json!({ "found": false }) };
    let game = stable_game(b);
    let cfg = crate::skin::cfg_text(&game);
    let mut skins: Vec<Value> = stable_skins(&game).into_iter().map(|n| json!({ "id": format!("stable:{n}"), "name": n, "client": "stable" })).collect();
    let r = realm(&lazer_files(b));
    if let Some(r) = &r {
        let mut lazer = crate::realm::skins(r).unwrap_or_default();
        lazer.sort_by_key(|(_, n)| n.to_lowercase());
        skins.extend(lazer.into_iter().map(|(id, n)| json!({ "id": format!("lazer:{id}"), "name": n, "client": "lazer" })));
    }
    let speed = |v: Option<String>| v.and_then(|v| v.parse::<f64>().ok()).filter(|v| (1.0..=40.0).contains(v)).map(f64::round);
    let install = super::find(&root);
    json!({
        "found": true,
        "why": install.err(),
        "running": super::running(),
        "skins": skins,
        "picked": saved(b),
        "speeds": {
            "stable": speed(cfg.as_deref().and_then(|t| crate::skin::cfg_value(t, "ManiaSpeed"))),
            "lazer": speed(r.as_ref().and_then(|r| crate::realm::mania_setting(r, "ScrollSpeed"))),
        },
    })
}

// a running Etterna has to take a change itself; this is set while one might not have yet
static WATCH: AtomicBool = AtomicBool::new(true);

// set up while Etterna was running without the noteskin picked: it only shows once Etterna restarts
static RESTART: AtomicBool = AtomicBool::new(false);

pub(crate) fn restart_pending() -> bool {
    RESTART.load(Ordering::Relaxed)
}

pub(crate) fn set_up(b: &Bridge, choice: &Choice) -> Result<Value, String> {
    let done = set_up_in(b, choice);
    match &done {
        Ok(d) => crate::log!("etterna: set up from {} at speed {} in {}{}", choice.skin, choice.speed, super::locate().map(|r| r.display().to_string()).unwrap_or_default(), if d["restart"] == true { ", needs a restart" } else { "" }),
        Err(e) => crate::log!("etterna: setting up from {} failed: {e}", choice.skin),
    }
    done
}

fn set_up_in(b: &Bridge, choice: &Choice) -> Result<Value, String> {
    if !(1.0..=40.0).contains(&choice.speed) {
        return Err("The speed goes from 1 to 40.".into());
    }
    let root = super::locate().ok_or("Etterna isn't installed here.")?;
    let at = super::find(&root)?;
    let (dir, name, keys, _, up) = source(b, choice)?;
    let running = super::running();
    // a running Etterna only picks up a change through the noteskin's own code, so only when it's
    // using that noteskin already, which it lists only if it was there as Etterna started
    let restart = running && !(super::noteskin_dir(&root).join("NoteSkin.lua").is_file() && super::uses_noteskin(&at));
    let edits = choice.edits.iter().filter_map(|(k, v)| Some((k.parse().ok()?, v.get("edits")?.as_str()?.to_string()))).collect();
    let converted = crate::skin_render::to_etterna(&dir, &root, &name, &edits, up)?;
    let given = format!("{keys:?}");
    let keys = if std::fs::read_to_string(keys_file(b)).is_ok_and(|k| k == given) { Default::default() } else { keys };
    let mut done = super::apply(&at, &converted, choice.speed, &keys, running)?;
    // a key Etterna can't take only matters in a keymode the player plays: their plays here say
    // which, and with none yet every keymode is told
    let played: std::collections::BTreeSet<usize> = b.st().queue.items.iter().filter_map(|i| i.play.keys.as_f64()).map(|k| k.round() as usize).collect();
    if !played.is_empty() {
        done.retain(|o| played.contains(&o.keys));
    }
    if !keys.is_empty() {
        let _ = std::fs::write(keys_file(b), &given);
    }
    std::fs::write(choice_file(b), serde_json::to_vec(choice).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    if running {
        WATCH.store(true, Ordering::Relaxed);
    }
    if restart {
        RESTART.store(true, Ordering::Relaxed);
    }
    Ok(json!({ "running": running, "restart": restart, "keys": done }))
}

// the osu! skin a choice is made from: its folder, name, the game's mania keys, which game, and the
// game's own scroll direction if it keeps one (lazer does; stable goes by the skin's UpsideDown)
type Source = (PathBuf, String, std::collections::BTreeMap<usize, Vec<Option<keys::Key>>>, &'static str, Option<bool>);

fn source(b: &Bridge, choice: &Choice) -> Result<Source, String> {
    let (client, id) = choice.skin.split_once(':').ok_or("Pick a skin first.")?;
    Ok(match client {
        "stable" => {
            let game = stable_game(b);
            let dir = game.join("Skins").join(id);
            if id.is_empty() || id.contains(['/', '\\']) || id.trim_matches('.').is_empty() || !dir.is_dir() {
                return Err("That skin isn't in osu!'s Skins folder anymore.".into());
            }
            let keys = crate::skin::cfg_text(&game).map(|t| keys::from_stable(&t)).unwrap_or_default();
            (dir, id.to_string(), keys, "stable", None)
        }
        "lazer" => {
            let id: uuid::Uuid = id.parse().map_err(|_| "Pick a skin first.")?;
            let files = lazer_files(b);
            let r = realm(&files).ok_or("osu!lazer's skins couldn't be read.")?;
            let skin = crate::realm::lazer_skin(&r, id).filter(|s| !s.files.is_empty()).ok_or("That skin isn't in osu!lazer anymore.")?;
            let dir = crate::skin::mirror(&b.env.data_dir.join("etterna skin"), &files, id, &skin.files).ok_or("osu!lazer's skin files couldn't be read.")?;
            let up = crate::realm::mania_setting(&r, "ScrollDirection").is_some_and(|v| v == "Up");
            (dir, skin.name, keys::from_lazer(&r), "lazer", Some(up))
        }
        _ => return Err("Pick a skin first.".into()),
    })
}

// the page picking a skin or speed: a skin's edits stay with it
pub(crate) fn pick(b: &Bridge, mut choice: Choice) -> Result<Value, String> {
    if let Some(was) = saved(b).filter(|was| was.skin == choice.skin) {
        choice.edits = was.edits;
    }
    set_up(b, &choice)
}

// the skin page asks for a preview's sprites one by one, and finding a lazer skin reads lazer's whole
// database each time: the one found is kept while the choice and the database stay as they were
type Editing = ((String, Option<std::time::SystemTime>), crate::skin::Found);
static EDITING: std::sync::Mutex<Option<Editing>> = std::sync::Mutex::new(None);

// the skin page, editing for Etterna: the skin Etterna is set up from
pub(crate) fn editing(b: &Bridge) -> Result<crate::skin::Found, &'static str> {
    let choice = saved(b).ok_or("etterna")?;
    let database = lazer_files(b).parent().map(|root| root.join("client.realm"));
    let key = (choice.skin.clone(), database.and_then(|d| std::fs::metadata(d).and_then(|m| m.modified()).ok()));
    let mut kept = EDITING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, found)) = kept.as_ref().filter(|(k, found)| *k == key && found.dir.is_dir()) {
        return Ok(found.clone());
    }
    let (dir, name, _, client, _) = source(b, &choice).map_err(|_| "etterna")?;
    let found = crate::skin::Found { dir, name, client, stored: false };
    *kept = Some((key, found.clone()));
    Ok(found)
}

pub(crate) fn edited(b: &Bridge) -> bool {
    saved(b).is_some_and(|c| !c.edits.is_empty())
}

pub(crate) fn applied(b: &Bridge) -> Value {
    json!(saved(b).map(|c| c.edits).unwrap_or_default())
}

// edits made for one keymode, set up in Etterna; None takes every keymode's off
pub(crate) fn apply_edits(b: &Bridge, keys: Option<(usize, String, Option<String>)>) -> Result<Value, String> {
    let mut choice = saved(b).ok_or("Set Etterna up from a skin first.")?;
    match keys {
        Some((keys, edits, state)) => {
            let state = state.and_then(|s| serde_json::from_str::<Value>(&s).ok()).unwrap_or(Value::Null);
            choice.edits.insert(keys.to_string(), json!({ "edits": edits, "state": state }));
        }
        None => choice.edits.clear(),
    }
    set_up(b, &choice)
}

// every few seconds: once Etterna closes, what it didn't take is written to its files, however long
// ago it was set up, and once as Hashi starts
pub(crate) fn tick(b: &Bridge) {
    // the reader knows without starting a program to ask, as Windows' check does
    let read = {
        let s = b.st();
        (s.reader.connected && s.reader.ett_read_at > 0).then(|| s.reader.etterna.is_some())
    };
    if read.unwrap_or_else(super::running) {
        WATCH.store(true, Ordering::Relaxed);
        return;
    }
    RESTART.store(false, Ordering::Relaxed);
    if !WATCH.swap(false, Ordering::Relaxed) {
        return;
    }
    let (Some(choice), Some(root)) = (saved(b), super::locate()) else { return };
    let Ok(at) = super::find(&root) else { return };
    if super::applied(&at, &super::noteskin_dir(&root)) {
        return;
    }
    let _ = set_up(b, &choice);
}
