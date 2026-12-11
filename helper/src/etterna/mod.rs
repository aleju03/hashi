// Etterna set up the way an osu!mania player has the game: their skin as a noteskin, downscroll at
// their scroll speed, the playfield where their skin puts it and their judgements. Etterna and its
// theme keep these in files they rewrite while running, so with Etterna open the settings go in a
// file the noteskin reads as a song loads, and it applies them the way the theme's own menu does.

pub(crate) mod app;
pub(crate) mod chart;
pub(crate) mod keys;
pub(crate) mod score;
pub(crate) mod songs;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::skin_render::EtternaSkin;

// where Etterna keeps its files: next to its program when it was installed portable, else in
// ~/.etterna on Linux and its install folder on Windows
pub(crate) fn locate() -> Option<PathBuf> {
    let mut at: Vec<PathBuf> = std::env::var_os("ETTERNA_DIR").map(PathBuf::from).into_iter().collect();
    if let Some(exe) = running_exe().or_else(seen) {
        at.extend(exe.ancestors().skip(1).take(2).map(Path::to_path_buf));
    }
    if cfg!(windows) {
        let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
        at.push(PathBuf::from(format!("{drive}\\Games\\Etterna")));
        for v in ["ProgramFiles", "ProgramFiles(x86)"] {
            if let Some(p) = std::env::var_os(v) {
                at.push(PathBuf::from(p).join("Etterna"));
            }
        }
    } else if let Some(home) = std::env::var_os("HOME") {
        at.push(PathBuf::from(home).join(".etterna"));
    }
    at.into_iter().find(|d| d.join("Save").join("Preferences.ini").is_file() || d.join("Save").join("LocalProfiles").is_dir())
}

pub(crate) fn running() -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        std::process::Command::new("tasklist")
            .args(["/FI", "IMAGENAME eq Etterna.exe", "/NH", "/FO", "CSV"])
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .output()
            .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).to_ascii_lowercase().contains("\"etterna.exe\""))
    }
    #[cfg(not(windows))]
    {
        running_exe().is_some()
    }
}

#[cfg(target_os = "linux")]
fn running_exe() -> Option<PathBuf> {
    std::fs::read_dir("/proc").ok()?.flatten().find_map(|e| {
        let pid = e.file_name();
        if !pid.to_string_lossy().bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        let comm = std::fs::read_to_string(e.path().join("comm")).ok()?;
        (comm.trim() == "Etterna").then(|| std::fs::read_link(e.path().join("exe")).ok()).flatten()
    })
}

// where the Etterna the reader last read runs from, kept after it closes so an install in a folder of
// its own is still found, and set up, once it's closed
static SEEN_EXE: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);

pub(crate) fn seen_exe(exe: &str) {
    *SEEN_EXE.lock().unwrap_or_else(|e| e.into_inner()) = Some(PathBuf::from(exe));
}

fn seen() -> Option<PathBuf> {
    SEEN_EXE.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

// the version of the Etterna last read, "0.74.4 windows" as the reader says it
static SEEN_VERSION: std::sync::Mutex<Option<(u32, u32, u32)>> = std::sync::Mutex::new(None);

fn version_of(version: &str) -> Option<(u32, u32, u32)> {
    let mut n = version.split_whitespace().next()?.split('.').map(|p| p.parse().ok());
    Some((n.next()??, n.next()??, n.next()??))
}

pub(crate) fn seen_version(version: &str) {
    if let Some(v) = version_of(version) {
        *SEEN_VERSION.lock().unwrap_or_else(|e| e.into_inner()) = Some(v);
    }
}

// the noteskin's watcher, which loads new songs, hangs from the overlay Lua can reach from 0.75 on
const WATCHER_FROM: (u32, u32, u32) = (0, 75, 0);

pub(crate) fn watcher_in(version: &str) -> bool {
    version_of(version).is_none_or(|v| v >= WATCHER_FROM)
}

// with no Etterna read yet, the newest is assumed
pub(crate) fn has_watcher() -> bool {
    SEEN_VERSION.lock().unwrap_or_else(|e| e.into_inner()).is_none_or(|v| v >= WATCHER_FROM)
}

#[cfg(not(target_os = "linux"))]
fn running_exe() -> Option<PathBuf> {
    seen()
}

// a file as Etterna names it, "/Songs/…", where it is on disk. Etterna lays the folders in
// AdditionalFolders over its own, and the ones in AdditionalSongFolders under /AdditionalSongs
pub(crate) fn song_file(root: &Path, named: &str) -> Option<PathBuf> {
    let prefs = std::fs::read_to_string(root.join("Save").join("Preferences.ini")).unwrap_or_default();
    let folders = |key: &str| -> Vec<PathBuf> {
        let v = prefs.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix('=')).unwrap_or("");
        v.split(',').map(str::trim).filter(|d| !d.is_empty()).map(PathBuf::from).collect()
    };
    let named = named.trim_start_matches('/');
    let (dirs, rest) = match named.split_once('/') {
        Some((top, rest)) if top.eq_ignore_ascii_case("AdditionalSongs") => (folders("AdditionalSongFolders"), rest),
        _ => (std::iter::once(root.to_path_buf()).chain(folders("AdditionalFolders")).collect(), named),
    };
    dirs.into_iter().map(|d| d.join(rest)).find(|p| p.is_file())
}

pub(crate) fn noteskin_dir(root: &Path) -> PathBuf {
    root.join("NoteSkins").join("global").join(crate::skin_render::ETTERNA_NOTESKIN)
}

// the CMod that moves notes as fast as osu!'s scroll speed does: osu! crosses 402 of the screen's
// 480ths in 11485 / speed ms whatever the hit position, a CMod moves 64 of them per beat of its BPM,
// scaled by the notefield's zoom
pub(crate) fn cmod(speed: f64, zoom: f64) -> f64 {
    (402.0 / 11.485 * speed * 60.0 / (64.0 * zoom)).round()
}

pub(crate) struct Install {
    pub root: PathBuf,
    pub profile: PathBuf,
    pub theme: String,
    pub guid: String,
    // Rebirth before 0.74 turns NoteFieldY around with Reverse; later ones check Reverse where it's
    // out of scope, so plus is always down
    pub flips_notefield: bool,
}

pub(crate) fn find(root: &Path) -> Result<Install, String> {
    let prefs = std::fs::read_to_string(root.join("Save").join("Preferences.ini")).map_err(|_| "Etterna hasn't been started here yet.".to_string())?;
    let pref = |key: &str| prefs.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix('=').map(str::trim).map(str::to_string));
    let id = pref("DefaultLocalProfileIDP1").filter(|v| !v.is_empty()).unwrap_or_else(|| "00000000".into());
    let profile = root.join("Save").join("LocalProfiles").join(id);
    if !profile.join("Etterna.xml").is_file() {
        return Err("Etterna has no profile yet. Start it once, then close it.".into());
    }
    let xml = std::fs::read_to_string(profile.join("Etterna.xml")).unwrap_or_default();
    let guid = xml.split_once("<Guid>").and_then(|(_, r)| r.split_once("</Guid>")).map(|(g, _)| g.trim().to_string()).unwrap_or_default();
    if guid.is_empty() {
        return Err("Etterna's profile isn't one this can read.".into());
    }
    Ok(Install { root: root.to_path_buf(), profile, theme: pref("Theme").unwrap_or_else(|| "Rebirth".into()), guid, flips_notefield: flips_notefield(root) })
}

// told by the theme's own code: 0.74 moved the notefield's placement into a command of its own. The
// theme is in the data folder for a portable install, else with the program
fn flips_notefield(root: &Path) -> bool {
    let program = running_exe().or_else(seen);
    let dirs = std::iter::once(root.to_path_buf()).chain(program.iter().flat_map(|e| e.ancestors().skip(1).take(2).map(Path::to_path_buf)).collect::<Vec<_>>());
    let file = |d: PathBuf| d.join("Themes").join("Rebirth").join("BGAnimations").join("ScreenGameplay overlay").join("elements").join("_gameplayelements.lua");
    dirs.into_iter().find_map(|d| std::fs::read_to_string(file(d)).ok()).is_some_and(|t| t.contains("NoteFieldY * (usingReverse and -1") && !t.contains("SetUpNotefieldCommand"))
}

// Etterna's game for a keycount, the part of the profile its modifiers are kept under
const GAMES: [(&str, &[usize]); 4] = [("dance", &[3, 4, 6, 8]), ("pump", &[5, 10]), ("kb7", &[7]), ("popn", &[9])];

// Keymaps.ini is written either way: a running Etterna reads it again as it applies the rest, and
// writes its own keys back as it closes, so a close before that has it all written again
pub(crate) fn apply(at: &Install, skin: &EtternaSkin, speed: f64, keys: &BTreeMap<usize, Vec<Option<keys::Key>>>, running: bool) -> Result<Vec<keys::Outcome>, String> {
    let version = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0).to_string();
    let done = if keys.is_empty() { vec![] } else { keys::write(&at.root.join("Save").join("Keymaps.ini"), keys, keys::names().as_ref())? };
    std::fs::write(skin.dir.join(PENDING), pending(at, skin, speed, !keys.is_empty(), &version)?).map_err(|e| e.to_string())?;
    if running {
        return Ok(done);
    }
    let mods = format!("C{}", cmod(speed, skin.receptor_size / 100.0));
    modifiers(&at.profile.join("Etterna.xml"), &at.root, &skin.name, &mods, skin)?;
    if at.theme == "Rebirth" {
        player_config(&at.profile.join("Rebirth_settings").join("playerConfig.lua"), skin, at.flips_notefield)?;
        if let Some(sheet) = &skin.judgements {
            judgement(&at.root.join("Save").join("Rebirth_settings").join("assetsConfig.lua"), &at.root, &at.guid, sheet)?;
        }
    }
    std::fs::write(at.root.join("Save").join(APPLIED), &version).map_err(|e| e.to_string())?;
    Ok(done)
}

// what the noteskin reads as a song loads, and what it writes back under Save once it has applied it
pub(crate) const PENDING: &str = "Hashi settings.lua";
pub(crate) const APPLIED: &str = "Hashi applied.txt";

// whether Etterna has taken the last settings written; if it closed before a song loaded, they're
// still to be written to its files
pub(crate) fn applied(at: &Install, skin_dir: &Path) -> bool {
    let read = |f: PathBuf| std::fs::read_to_string(f).ok();
    let version = read(skin_dir.join(PENDING)).and_then(|t| t.split_once("version = \"").and_then(|(_, r)| r.split_once('"')).map(|(v, _)| v.to_string()));
    version.is_none_or(|v| read(at.root.join("Save").join(APPLIED)).is_some_and(|a| a.trim() == v))
}

// a Lua table: the speed, the size, each keycount's places and sizes in the theme, the judgements
fn pending(at: &Install, skin: &EtternaSkin, speed: f64, keys: bool, version: &str) -> Result<String, String> {
    let mut out = format!(
        "return {{\n  version = \"{version}\",\n  noteskin = {:?},\n  cmod = {},\n  receptor_size = {},\n",
        skin.name,
        cmod(speed, skin.receptor_size / 100.0),
        skin.receptor_size.round()
    );
    if keys {
        out.push_str("  keys = true,\n");
    }
    if let Some(sheet) = &skin.judgements {
        let rel = sheet.strip_prefix(&at.root).map_err(|e| e.to_string())?.to_string_lossy().replace('\\', "/");
        out.push_str(&format!("  judgment = {rel:?},\n"));
    }
    out.push_str("  modes = {\n");
    for l in &skin.layouts {
        let (xy, size) = mode_values(l, at.flips_notefield);
        let list = |v: &[(&str, f64)]| v.iter().map(|(k, n)| format!("{k} = {n}")).collect::<Vec<_>>().join(", ");
        out.push_str(&format!("    [\"{}K\"] = {{ xy = {{ {} }}, size = {{ {} }}, up = {} }},\n", l.keys, list(&xy), list(&size), l.up));
    }
    out.push_str("  },\n}\n");
    Ok(out)
}

type Values = Vec<(&'static str, f64)>;

// a keycount's values in the theme's two tables: places, and sizes and gaps
fn mode_values(l: &crate::skin_render::EtternaLayout, flips: bool) -> (Values, Values) {
    // played downscroll is Etterna with Reverse
    let notefield_y = if flips && !l.up { -l.notefield_y } else { l.notefield_y };
    let xy = vec![("NoteFieldX", l.notefield_x), ("NoteFieldY", notefield_y), ("JudgmentX", 0.0), ("JudgmentY", l.judgement_y), ("ComboX", 0.0), ("ComboY", l.combo_y)];
    let mut size = vec![("NoteFieldSpacing", l.spacing), ("NoteFieldWidth", 1.0), ("NoteFieldHeight", 1.0), ("JudgmentZoom", l.judgement_zoom)];
    if l.own_combo {
        size.push(("ComboZoom", 0.0));
    }
    (xy, size)
}

// each game's modifiers: the speed, the way up and the noteskin in place of whatever was there
fn modifiers(xml: &Path, root: &Path, noteskin: &str, speed: &str, skin: &EtternaSkin) -> Result<(), String> {
    let text = one_modifiers_block(std::fs::read_to_string(xml).map_err(|e| e.to_string())?);
    let (open, close) = ("<DefaultModifiers>", "</DefaultModifiers>");
    let mut out = text.clone();
    let (start, end) = match (text.find(open), text.find(close)) {
        (Some(s), Some(e)) if e > s => (s + open.len(), e),
        _ => {
            let at = text.find("</GeneralData>").ok_or("Etterna's profile isn't one this can read.")?;
            out.insert_str(at, &format!("{open}\n{close}\n"));
            (at + open.len(), at + open.len() + 1)
        }
    };
    let mut inner = out[start..end].to_string();
    for (game, counts) in GAMES {
        let skins = noteskins(root, game);
        // a game with several keycounts goes the way its usual one does: 4K for dance, 5K for pump
        let up = counts.iter().find(|k| [4, 5].contains(*k)).or(counts.first()).and_then(|k| skin.layouts.iter().find(|l| l.keys == *k)).is_some_and(|l| l.up);
        let (o, c) = (format!("<{game}>"), format!("</{game}>"));
        let old = inner.find(&o).and_then(|s| inner[s..].find(&c).map(|e| (s, s + e + c.len())));
        let kept: Vec<String> = old
            .map(|(s, e)| inner[s + o.len()..e - c.len()].to_string())
            .unwrap_or_default()
            .split(',')
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty() && !is_speed(t) && !t.eq_ignore_ascii_case("reverse") && !skins.iter().any(|n| n.eq_ignore_ascii_case(t)))
            .collect();
        let mut mods = vec![speed.to_string()];
        if !up {
            mods.push("Reverse".into());
        }
        mods.extend(kept);
        mods.push(noteskin.to_string());
        let line = format!("{o}{}{c}", mods.join(", "));
        match old {
            Some((s, e)) => inner.replace_range(s..e, &line),
            None => inner.push_str(&format!("{line}\n")),
        }
    }
    out.replace_range(start..end, &inner);
    write_kept(xml, &out)
}

const EMPTY_MODIFIERS: &str = "<DefaultModifiers/>";

// Etterna saves no modifiers as <DefaultModifiers/>, and reads only the first block, so one written
// after it would never be read
fn one_modifiers_block(text: String) -> String {
    if text.contains("<DefaultModifiers>") {
        text.replace(&format!("{EMPTY_MODIFIERS}\n"), "").replace(EMPTY_MODIFIERS, "")
    } else {
        text.replacen(EMPTY_MODIFIERS, "<DefaultModifiers>\n</DefaultModifiers>", 1)
    }
}

// the modifiers Etterna reads: the first block, empty if that's <DefaultModifiers/>
fn read_modifiers(text: &str) -> &str {
    let Some(at) = text.find("<DefaultModifiers") else { return "" };
    let rest = &text[at..];
    if rest.starts_with(EMPTY_MODIFIERS) {
        return "";
    }
    rest.split_once("</DefaultModifiers>").map_or("", |(m, _)| m)
}

// whether the profile's modifiers, as Etterna last saved them, pick the noteskin
pub(crate) fn uses_noteskin(at: &Install) -> bool {
    let text = std::fs::read_to_string(at.profile.join("Etterna.xml")).unwrap_or_default();
    let name = crate::skin_render::ETTERNA_NOTESKIN;
    read_modifiers(&text).split(['>', '<', ',']).any(|t| t.trim().eq_ignore_ascii_case(name))
}

fn is_speed(t: &str) -> bool {
    let t = t.to_ascii_lowercase();
    let num = |s: &str| !s.is_empty() && s.parse::<f64>().is_ok();
    t.strip_prefix('c').is_some_and(num) || t.strip_prefix('m').is_some_and(num) || t.strip_suffix('x').is_some_and(num)
}

fn noteskins(root: &Path, game: &str) -> Vec<String> {
    [game, "global"]
        .iter()
        .flat_map(|g| std::fs::read_dir(root.join("NoteSkins").join(g)).into_iter().flatten().flatten())
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect()
}

// Rebirth's settings are a Lua table it wrote itself: numbers are swapped in place, per keycount
fn player_config(file: &Path, skin: &EtternaSkin, flips: bool) -> Result<(), String> {
    let mut text = std::fs::read_to_string(file).map_err(|_| "Start Etterna once with this profile, then close it.".to_string())?;
    set_number(&mut text, 0..usize::MAX, "ReceptorSize", skin.receptor_size.round());
    for l in &skin.layouts {
        let mode = format!("[\"{}K\"]", l.keys);
        let (xy, size) = mode_values(l, flips);
        if let Some(r) = block(&text, "GameplayXYCoordinates", &mode) {
            for (key, v) in xy {
                set_number(&mut text, r.clone(), key, v);
            }
        }
        if let Some(r) = block(&text, "GameplaySizes", &mode) {
            for (key, v) in size {
                set_number(&mut text, r.clone(), key, v);
            }
        }
    }
    write_kept(file, &text)
}

// the braces of `mode`'s table inside `section`'s; Rebirth's keycount tables hold no tables
fn block(text: &str, section: &str, mode: &str) -> Option<std::ops::Range<usize>> {
    let s = text.find(&format!("{section}= {{"))?;
    let m = s + text[s..].find(mode)?;
    let open = m + text[m..].find('{')?;
    let close = open + text[open..].find('}')?;
    Some(open..close)
}

// `key= <number>` inside `range`, which keeps its place when the number's length changes
fn set_number(text: &mut String, range: std::ops::Range<usize>, key: &str, value: f64) {
    let end = range.end.min(text.len());
    let pat = format!("{key}= ");
    let Some(at) = text[range.start..end].find(&pat).map(|i| range.start + i + pat.len()) else { return };
    let len = text[at..].find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-')).unwrap_or(0);
    let v = if value.fract().abs() < 1e-9 { format!("{}", value as i64) } else { format!("{value:.6}") };
    text.replace_range(at..at + len, &v);
}

// the judgement sheet for this profile, as Rebirth's asset picker sets it: by the profile's GUID
fn judgement(file: &Path, root: &Path, guid: &str, sheet: &Path) -> Result<(), String> {
    let rel = sheet.strip_prefix(root).map_err(|e| e.to_string())?.to_string_lossy().replace('\\', "/");
    let entry = format!("[\"{guid}\"]= \"{rel}\"");
    let text = std::fs::read_to_string(file).unwrap_or_else(|_| "return {\n}".into());
    let unreadable = || "Rebirth's asset settings aren't ones this can read.".to_string();
    let out = match text.find("judgment= {") {
        Some(s) => {
            let open = s + "judgment= ".len();
            let close = open + text[open..].find('}').ok_or_else(unreadable)?;
            let kept: Vec<&str> = text[open + 1..close]
                .split(',')
                .map(str::trim)
                .filter(|e| !e.is_empty() && !e.starts_with(&format!("[\"{guid}\"]")))
                .collect();
            let mut entries = kept.join(", ");
            if !entries.is_empty() {
                entries.push_str(", ");
            }
            format!("{}{{{entries}{entry}}}{}", &text[..open], &text[close + 1..])
        }
        None => {
            let e = text.rfind('}').ok_or_else(unreadable)?;
            format!("{}, \n  judgment= {{{entry}}}}}{}", text[..e].trim_end(), &text[e + 1..])
        }
    };
    std::fs::create_dir_all(file.parent().unwrap_or(root)).map_err(|e| e.to_string())?;
    write_kept(file, &out)
}

// the old file stays beside it the first time, so a player can always go back to their own setup
fn write_kept(file: &Path, text: &str) -> Result<(), String> {
    let kept = file.with_extension(format!("{}.before-hashi", file.extension().and_then(|e| e.to_str()).unwrap_or("")));
    if file.is_file() && !kept.exists() {
        std::fs::copy(file, &kept).map_err(|e| e.to_string())?;
    }
    let part = file.with_extension("hashi-part");
    std::fs::write(&part, text).map_err(|e| e.to_string())?;
    std::fs::rename(&part, file).map_err(|e| e.to_string())
}

// a song's background: its chart's #BACKGROUND, or else the image in its folder named like one, or else its biggest
pub(crate) fn background(chart: &Path) -> Option<PathBuf> {
    song_image(chart, "#BACKGROUND:", &["bg", "background"], false)
}

// the song's banner: the one named, one named like a banner, else a wide image
pub(crate) fn banner(chart: &Path) -> Option<PathBuf> {
    song_image(chart, "#BANNER:", &["bn", "banner"], true)
}

fn song_image(chart: &Path, tag: &str, like: &[&str], banner: bool) -> Option<PathBuf> {
    let dir = chart.parent()?;
    let images: Vec<(PathBuf, String, u64)> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            let name = e.file_name().to_string_lossy().to_lowercase();
            let image = [".png", ".jpg", ".jpeg", ".bmp"].iter().any(|x| name.ends_with(x));
            let size = e.metadata().ok().filter(|m| m.is_file())?.len();
            image.then_some((path, name, size))
        })
        .collect();
    let bytes = crate::read_capped_sync(chart, crate::MAX_CHART_BYTES).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    // tags are matched in any case, and the file named too: the songs come from windows
    let named = text.to_ascii_uppercase().find(tag).and_then(|at| {
        let rest = &text[at + tag.len()..];
        let value = rest[..rest.find(';').unwrap_or(rest.len())].trim().to_lowercase();
        (!value.is_empty()).then_some(value)
    });
    let by_name = named.and_then(|n| images.iter().find(|(_, name, _)| *name == n));
    let like_one = || images.iter().find(|(_, name, _)| like.iter().any(|l| name.contains(l)));
    // a banner is far wider than tall; a background, the biggest image there
    let wide = || images.iter().find(|(p, _, _)| image::image_dimensions(p).ok().is_some_and(|(w, h)| h > 0 && f64::from(w) / f64::from(h) > 2.5));
    let biggest = || images.iter().max_by_key(|(_, _, size)| *size);
    let found = by_name.or_else(like_one);
    if banner { found.or_else(wide) } else { found.or_else(biggest) }.map(|(p, _, _)| p.clone())
}

#[cfg(test)]
mod tests {
    #[test]
    fn songs_in_extra_folders_are_found() {
        let dir = std::env::temp_dir().join(format!("hashi-ett-songs-{}", std::process::id()));
        let (root, extra) = (dir.join("etterna"), dir.join("more songs"));
        for d in [root.join("Save"), root.join("Songs/a/b"), extra.join("c/d")] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(root.join("Save/Preferences.ini"), format!("[Options]\nAdditionalSongFolders={}\n", extra.display())).unwrap();
        std::fs::write(root.join("Songs/a/b/x.sm"), "").unwrap();
        std::fs::write(extra.join("c/d/y.ssc"), "").unwrap();
        assert_eq!(super::song_file(&root, "/Songs/a/b/x.sm"), Some(root.join("Songs/a/b/x.sm")));
        assert_eq!(super::song_file(&root, "/AdditionalSongs/c/d/y.ssc"), Some(extra.join("c/d/y.ssc")));
        assert_eq!(super::song_file(&root, "/Songs/c/d/y.ssc"), None);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn modifiers_go_where_etterna_reads_them() {
        let fresh = "<GeneralData>\n<DefaultModifiers/>\n<Guid>x</Guid>\n</GeneralData>";
        assert_eq!(super::one_modifiers_block(fresh.into()), "<GeneralData>\n<DefaultModifiers>\n</DefaultModifiers>\n<Guid>x</Guid>\n</GeneralData>");
        let twice = "<GeneralData>\n<DefaultModifiers/>\n<Guid>x</Guid>\n<DefaultModifiers>\n<dance>C820, Hashi</dance>\n</DefaultModifiers>\n</GeneralData>";
        assert_eq!(super::read_modifiers(twice), "");
        let fixed = super::one_modifiers_block(twice.into());
        assert_eq!(fixed.matches("DefaultModifiers>").count(), 2);
        assert!(super::read_modifiers(&fixed).contains("Hashi"));
    }

    // 0.72's Rebirth turns NoteFieldY around with Reverse, so downscroll's is stored the other way
    #[test]
    fn notefield_y_follows_the_theme() {
        let dir = std::env::temp_dir().join(format!("hashi-ett-flip-{}", std::process::id()));
        let elements = dir.join("Themes/Rebirth/BGAnimations/ScreenGameplay overlay/elements");
        std::fs::create_dir_all(&elements).unwrap();
        let file = elements.join("_gameplayelements.lua");
        let old = "local usingReverse = x\nnf:addy(MovableValues.NoteFieldY * (usingReverse and -1 or 1))";
        std::fs::write(&file, old).unwrap();
        let flips_old = super::flips_notefield(&dir);
        std::fs::write(&file, format!("SetUpNotefieldCommand = function(self)\n{old}")).unwrap();
        let flips_new = super::flips_notefield(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(flips_old && !flips_new);
        let l = crate::skin_render::EtternaLayout { keys: 4, notefield_x: 0.0, notefield_y: 30.0, spacing: 0.0, judgement_y: 0.0, judgement_zoom: 1.0, combo_y: 0.0, own_combo: false, up: false };
        let y = |flips| super::mode_values(&l, flips).0.iter().find(|(k, _)| *k == "NoteFieldY").unwrap().1;
        assert_eq!((y(false), y(true)), (30.0, -30.0));
    }

    // the watcher that loads new songs came in 0.75: older builds need Ctrl+Q, and are asked to update
    #[test]
    fn the_watcher_goes_by_version() {
        assert!(super::watcher_in("0.75.0 linux") && super::watcher_in("0.75.1 windows") && super::watcher_in("0.76.2"));
        assert!(!super::watcher_in("0.74.4 windows") && !super::watcher_in("0.72.3"));
        assert!(super::watcher_in("nightly"));
    }

    #[test]
    fn speed_matches_osu() {
        // lazer's 31 at Etterna's own size, and on a notefield 1.28 times as big
        assert_eq!(super::cmod(31.0, 1.0), 1017.0);
        assert_eq!(super::cmod(31.0, 1.28), 795.0);
    }

    #[test]
    fn numbers_are_swapped_in_place() {
        let mut t = String::from("return {\n  ReceptorSize= 100, GameplaySizes= {\n    [\"4K\"]= {NoteFieldSpacing= 0, JudgmentZoom= 1}, \n    [\"5K\"]= {NoteFieldSpacing= 0}}}");
        super::set_number(&mut t, 0..usize::MAX, "ReceptorSize", 128.0);
        let r = super::block(&t, "GameplaySizes", "[\"4K\"]").unwrap();
        super::set_number(&mut t, r, "NoteFieldSpacing", -2.5);
        assert!(t.contains("ReceptorSize= 128,"));
        assert!(t.contains("[\"4K\"]= {NoteFieldSpacing= -2.500000, JudgmentZoom= 1}"));
        assert!(t.contains("[\"5K\"]= {NoteFieldSpacing= 0}"));
    }

    #[test]
    fn judgement_is_set_for_the_profile() {
        let dir = std::env::temp_dir().join(format!("hashi-ett-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Save")).unwrap();
        let file = dir.join("Save").join("assets.lua");
        std::fs::write(&file, "return {\n  avatar= {default= \"a.png\"}, \n  judgment= {default= \"d.png\", \n    [\"other\"]= \"o.png\", [\"me\"]= \"old.png\"}}").unwrap();
        super::judgement(&file, &dir, "me", &dir.join("Assets").join("j.png")).unwrap();
        let t = std::fs::read_to_string(&file).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(t.contains("judgment= {default= \"d.png\", [\"other\"]= \"o.png\", [\"me\"]= \"Assets/j.png\"}}"), "{t}");
    }

    // sets up the Etterna in HASHI_ETTERNA from the skin in HASHI_SKIN at scroll speed HASHI_SPEED
    #[test]
    #[ignore]
    fn set_up_a_local_etterna() {
        let root = std::path::PathBuf::from(std::env::var("HASHI_ETTERNA").unwrap());
        let skin = std::env::var("HASHI_SKIN").unwrap();
        let name = std::env::var("HASHI_SKIN_NAME").unwrap();
        let speed: f64 = std::env::var("HASHI_SPEED").unwrap().parse().unwrap();
        let at = super::find(&root).unwrap();
        let converted = crate::skin_render::to_etterna(std::path::Path::new(&skin), &root, &name, &Default::default(), None).unwrap();
        let running = std::env::var("HASHI_RUNNING").is_ok();
        let keys = crate::realm::Realm::open(std::fs::read(format!("{}/.local/share/osu/client.realm", std::env::var("HOME").unwrap())).unwrap()).map(|r| super::keys::from_lazer(&r)).unwrap_or_default();
        println!("{:?}", super::apply(&at, &converted, speed, &keys, running).unwrap());
        println!("applied {}", super::applied(&at, &converted.dir));
        println!("receptor size {:.1}, {}", converted.receptor_size, super::cmod(speed, converted.receptor_size / 100.0));
        for l in &converted.layouts {
            println!("{}K x {:.2} y {:.2} spacing {:.2} judgement {:.2} combo {:.2}", l.keys, l.notefield_x, l.notefield_y, l.spacing, l.judgement_y, l.combo_y);
        }
    }
}
