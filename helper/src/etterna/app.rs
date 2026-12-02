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
}

fn choice_file(b: &Bridge) -> PathBuf {
    b.env.data_dir.join("etterna.json")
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

pub(crate) fn set_up(b: &Bridge, choice: &Choice) -> Result<Value, String> {
    if !(1.0..=40.0).contains(&choice.speed) {
        return Err("The speed goes from 1 to 40.".into());
    }
    let root = super::locate().ok_or("Etterna isn't installed here.")?;
    let at = super::find(&root)?;
    let (client, id) = choice.skin.split_once(':').ok_or("Pick a skin first.")?;
    let (dir, name, keys) = match client {
        "stable" => {
            let game = stable_game(b);
            let dir = game.join("Skins").join(id);
            if id.is_empty() || id.contains(['/', '\\']) || id.trim_matches('.').is_empty() || !dir.is_dir() {
                return Err("That skin isn't in osu!'s Skins folder anymore.".into());
            }
            let keys = crate::skin::cfg_text(&game).map(|t| keys::from_stable(&t)).unwrap_or_default();
            (dir, id.to_string(), keys)
        }
        "lazer" => {
            let id: uuid::Uuid = id.parse().map_err(|_| "Pick a skin first.")?;
            let files = lazer_files(b);
            let r = realm(&files).ok_or("osu!lazer's skins couldn't be read.")?;
            let skin = crate::realm::lazer_skin(&r, id).filter(|s| !s.files.is_empty()).ok_or("That skin isn't in osu!lazer anymore.")?;
            let dir = crate::skin::mirror(&b.env.data_dir.join("etterna skin"), &files, id, &skin.files).ok_or("osu!lazer's skin files couldn't be read.")?;
            (dir, skin.name, keys::from_lazer(&r))
        }
        _ => return Err("Pick a skin first.".into()),
    };
    let running = super::running();
    // a running Etterna only picks up a change through the noteskin's own code, so only when it's
    // using that noteskin already, which it lists only if it was there as Etterna started
    let restart = running && !(super::noteskin_dir(&root).join("NoteSkin.lua").is_file() && super::uses_noteskin(&at));
    let converted = crate::skin_render::to_etterna(&dir, &root, &name)?;
    let done = super::apply(&at, &converted, choice.speed, &keys, running)?;
    std::fs::write(choice_file(b), serde_json::to_vec(choice).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    if running {
        WATCH.store(true, Ordering::Relaxed);
    }
    Ok(json!({ "running": running, "restart": restart, "keys": done }))
}

// every few seconds while a change waits on a running Etterna, and once as Hashi starts
pub(crate) fn tick(b: &Bridge) {
    if !WATCH.load(Ordering::Relaxed) || super::running() {
        return;
    }
    WATCH.store(false, Ordering::Relaxed);
    let (Some(choice), Some(root)) = (saved(b), super::locate()) else { return };
    let Ok(at) = super::find(&root) else { return };
    if super::applied(&at, &super::noteskin_dir(&root)) {
        return;
    }
    if let Err(e) = set_up(b, &choice) {
        crate::log!("etterna: {e}");
    }
}
