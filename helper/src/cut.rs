use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

use crate::beatmap::parse_int;
use crate::practice::{decode, decode_each, general_value, or, sanitize, Chunk, Mix, Pcm};
use crate::{log, Bridge};

// what cuts were called before, see practice::is_practice
pub(crate) const MARK: &str = "Hashi cut";
const AUDIO_FILE: &str = "hashi-cut.ogg";
const START_SILENCE_MS: f64 = 1000.0;
const LEAD_MS: f64 = 1500.0;
const HOLD_MS: f64 = 500.0;
const FADE_MS: f64 = 1500.0;
const SAMPLES_MAX_BYTES: u64 = 64 << 20;
const SHORTEST_MS: f64 = 1000.0;

pub(crate) struct Source {
    pub md5: String,
    pub chart: PathBuf,
    pub audio: PathBuf,
    pub background: Option<PathBuf>,
    pub lazer: bool,
    // an Etterna chart, as the .osu it's converted to: what's made goes to Etterna, on the chart's own timing
    pub etterna: Option<crate::etterna::songs::Origin>,
}

// by md5, so the map cut is the one the page shows even after another is selected
static SOURCES: Mutex<Vec<Arc<Source>>> = Mutex::new(Vec::new());

fn remember(s: Source) {
    let mut all = SOURCES.lock().unwrap_or_else(|e| e.into_inner());
    all.retain(|x| x.md5 != s.md5);
    if all.len() >= 8 {
        all.remove(0);
    }
    all.push(Arc::new(s));
}

pub(crate) fn source(md5: &str) -> Option<Arc<Source>> {
    SOURCES.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|s| s.md5 == md5).cloned()
}

fn selected_background(b: &Bridge) -> Option<PathBuf> {
    let (rel, folder, lazer_dir) = {
        let s = b.st();
        let frame = s.reader.last_frame.as_ref()?;
        let text = |p: &str| frame.pointer(p).and_then(Value::as_str).filter(|x| !x.is_empty()).map(String::from);
        (text("/files/background")?, text("/folders/beatmap"), (s.reader.client.as_deref() == Some("lazer")).then(|| s.reader.lazer_files_dir.clone()))
    };
    if [rel.as_str(), folder.as_deref().unwrap_or("")].iter().any(|p| p.split(['/', '\\']).any(|c| c == "..")) {
        return None;
    }
    let f = match lazer_dir {
        Some(dir) => dir.join(rel),
        None => b.songs_dir().join(folder?.replace('\\', "/")).join(rel.replace('\\', "/")),
    };
    f.is_file().then_some(f)
}

pub(crate) struct Selected {
    pub md5: String,
    pub text: String,
    pub chart: crate::beatmap::Chart,
    // the Etterna chart's key
    pub etterna: Option<String>,
}

// the chart selected in Etterna, as the .osu it's sent as, kept where make can read it again
async fn load_etterna(b: &Arc<Bridge>) -> Result<Selected, (u16, Value)> {
    let (chart, key) = {
        let s = b.st();
        (s.reader.ett_chart.clone(), s.reader.etterna.as_ref().and_then(|e| e.pointer("/chart/key")).and_then(Value::as_str).map(String::from))
    };
    let Some(key) = key else { return Err((404, json!({ "error": "Pick a chart in Etterna first." }))) };
    let Some(c) = chart.filter(|c| c.key == key) else { return Err((409, json!({ "error": "Still reading this chart. Try again in a moment." }))) };
    let parsed = match crate::beatmap::parse_chart(&c.osu) {
        Ok(p) if !p.notes.is_empty() => p,
        _ => return Err((422, json!({ "error": "This chart has no notes." }))),
    };
    let Some(audio) = c.music.clone() else { return Err((404, json!({ "error": "Couldn't find this chart's song." }))) };
    let dir = b.env.data_dir.join("etterna charts");
    let file = dir.join(format!("{}.osu", c.md5));
    if let Err(e) = crate::create_private_dir(&dir).await {
        return Err((500, json!({ "error": e.to_string() })));
    }
    if let Err(e) = tokio::fs::write(&file, &c.osu).await {
        return Err((500, json!({ "error": e.to_string() })));
    }
    let path = c.path.clone();
    let background = tokio::task::spawn_blocking(move || crate::etterna::background(&path)).await.ok().flatten();
    let origin = crate::etterna::songs::Origin { chart: c.path.clone(), keys: c.keys, difficulty: c.difficulty, meter: c.meter };
    remember(Source { md5: c.md5.clone(), chart: file, audio, background, lazer: false, etterna: Some(origin) });
    Ok(Selected { md5: c.md5.clone(), text: c.osu.clone(), chart: parsed, etterna: Some(key) })
}

// the map selected in osu!, or the chart in Etterna while it's the game, remembered by md5 for make and rate::make
pub(crate) async fn load_selected(b: &Arc<Bridge>) -> Result<Selected, (u16, Value)> {
    if crate::game::etterna_active(&b.st()) {
        return load_etterna(b).await;
    }
    let Some(chart) = crate::skin::selected_chart(b) else { return Err((404, json!({ "error": "Select a map in osu! first." }))) };
    let lazer = b.st().reader.client.as_deref() == Some("lazer");
    let Ok(bytes) = crate::read_capped(&chart, crate::MAX_CHART_BYTES).await else { return Err((404, json!({ "error": "Couldn't read the map." }))) };
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let parsed = match crate::beatmap::parse_chart(&text) {
        Ok(c) if !c.notes.is_empty() => c,
        Ok(_) => return Err((422, json!({ "error": "This map has no notes." }))),
        Err(_) => return Err((422, json!({ "error": "That isn't a mania map." }))),
    };
    let md5 = crate::replays::md5_hex(&bytes);
    let Some(audio) = crate::practice::selected_audio(b, &md5) else { return Err((404, json!({ "error": "Couldn't find this map's song." }))) };
    let background = selected_background(b);
    remember(Source { md5: md5.clone(), chart, audio, background, lazer, etterna: None });
    Ok(Selected { md5, text, chart: parsed, etterna: None })
}

pub(crate) async fn map(b: &Arc<Bridge>) -> (u16, Value) {
    let s = match load_selected(b).await {
        Ok(s) => s,
        Err(e) => return e,
    };
    let meta = |k: &str| general_value(&s.text, k);
    let difficulty = |k: &str| crate::rate::difficulty_value(&s.text, k).and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite());
    let notes: Vec<Value> = s.chart.notes.iter().map(|n| json!([n.column, n.time, if n.is_hold { json!(n.end_time) } else { Value::Null }])).collect();
    let length = s.chart.notes.iter().map(|n| n.end_time.max(n.time)).fold(0.0, f64::max);
    let beat = crate::practice::longest_beat(s.chart.timing_points.iter().map(|p| (p.time, p.beat_length)), length);
    // red lines, for where a full LN lets go
    let reds: Vec<Value> = points(&s.text).iter().filter(|p| p.red).map(|p| json!([p.time, p.beat])).collect();
    (
        200,
        json!({
            "md5": s.md5,
            "keys": s.chart.keys,
            "od": difficulty("OverallDifficulty").unwrap_or(s.chart.od),
            "hp": difficulty("HPDrainRate").unwrap_or(5.0),
            "bpm": (60000.0 / beat * 100.0).round() / 100.0,
            "reds": reds,
            "artist": meta("Artist"),
            "title": meta("Title"),
            "version": meta("Version"),
            "notes": notes,
            "etterna": s.etterna,
        }),
    )
}

// [rate u32][channels u32][mono i16...], so the page doesn't need a decoder for the format.
// At another speed it's stretched with the pitch kept: the page does NC and DC by playing it faster
pub(crate) async fn song(md5: &str, speed: f64) -> Option<Vec<u8>> {
    let src = source(md5)?;
    tokio::task::spawn_blocking(move || {
        let mut mono: Vec<f32> = vec![];
        let rate = decode_each(&src.audio, 0.0, f64::INFINITY, |chunk, ch| {
            let ch = ch.max(1);
            match chunk {
                Chunk::Samples(s) => mono.extend(s.chunks(ch).map(|f| f.iter().sum::<f32>() / ch as f32)),
                Chunk::Silence(n) => mono.resize(mono.len() + n / ch, 0.0),
            }
        })
        .map_err(|e| log!("cut: {e}"))
        .ok()?;
        let mut pcm = Pcm { rate, channels: 1, samples: mono };
        if speed != 1.0 {
            pcm = crate::rate::changed(&pcm, speed, true);
        }
        let mut out = Vec::with_capacity(8 + pcm.samples.len() * 2);
        out.extend_from_slice(&rate.to_le_bytes());
        out.extend_from_slice(&1u32.to_le_bytes());
        for x in &pcm.samples {
            out.extend_from_slice(&((x.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
        }
        Some(out)
    })
    .await
    .ok()
    .flatten()
}

// from and to are map ms, notes whose heads fall between them are kept
pub(crate) async fn make(b: &Arc<Bridge>, md5: &str, from: f64, to: f64, name: Option<String>, c: crate::rate::Changes) -> (u16, Value) {
    let Some(src) = source(md5) else { return (404, json!({ "error": "This map isn't open here anymore. Open it again." })) };
    if !(from.is_finite() && to.is_finite() && from >= 0.0 && to - from >= SHORTEST_MS) {
        return (400, json!({ "error": "Pick a stretch at least a second long." }));
    }
    let Some(speed) = crate::rate::checked(c.rate) else { return (400, json!({ "error": crate::rate::RANGE_ERROR })) };
    let c = crate::rate::Changes { rate: speed, ..c };
    if src.lazer && speed != 1.0 {
        return (400, json!({ "error": "Use Rate Adjust in lazer." }));
    }
    let bytes = match crate::read_capped(&src.chart, crate::MAX_CHART_BYTES).await {
        Ok(b) if crate::replays::md5_hex(&b) == src.md5 => b,
        _ => return (409, json!({ "error": "The map changed since it was opened here. Open it again." })),
    };
    let out_dir = b.env.data_dir.join("cuts");
    if let Err(e) = crate::create_private_dir(&out_dir).await {
        return (500, json!({ "error": e.to_string() }));
    }
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let src2 = src.clone();
    let name = name.map(|n| clean_name(&n)).filter(|n| !n.is_empty());
    let made = tokio::task::spawn_blocking(move || render(&text, &src2, from, to, name.as_deref(), &c, &out_dir)).await.unwrap_or_else(|_| Err("Couldn't make the map.".into()));
    match made {
        Ok(m) if src.etterna.is_some() => {
            let file = PathBuf::from(&m.file);
            let (src2, shift) = (src.clone(), m.shift);
            let added = tokio::task::spawn_blocking(move || to_etterna(&src2, &file, shift)).await.unwrap_or_else(|_| Err("Couldn't make the song.".into()));
            let _ = std::fs::remove_file(&m.file);
            match added {
                Ok(dir) => {
                    log!("cut {} made for Etterna, {} notes", m.version, m.notes);
                    (200, json!({ "version": m.version, "file": dir.to_string_lossy(), "notes": m.notes, "md5": m.md5, "etterna": etterna_loads() }))
                }
                Err(e) => {
                    log!("cut: {e}");
                    (422, json!({ "error": e }))
                }
            }
        }
        Ok(m) => {
            log!("cut {} made, {} notes", m.version, m.notes);
            remember_cut(b, &m.md5).await;
            crate::practice::open_in_osu(b, src.lazer, Path::new(&m.file));
            (200, json!({ "version": m.version, "file": m.file, "notes": m.notes, "md5": m.md5 }))
        }
        Err(e) => {
            log!("cut: {e}");
            (422, json!({ "error": e }))
        }
    }
}

// a cut made as an .osz, as an Etterna song: its .osu, the song cut to fit and the background
fn to_etterna(src: &Source, osz: &Path, shift: f64) -> Result<PathBuf, String> {
    let origin = src.etterna.as_ref().ok_or("Not an Etterna chart.")?;
    use std::io::Read as _;
    let bad = |e: &dyn std::fmt::Display| format!("Couldn't make the song ({e}).");
    let mut zip = zip::ZipArchive::new(std::fs::File::open(osz).map_err(|e| bad(&e))?).map_err(|e| bad(&e))?;
    let (mut osu, mut audio, mut bg) = (String::new(), vec![], None);
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).map_err(|e| bad(&e))?;
        let name = f.name().to_string();
        let mut bytes = vec![];
        f.read_to_end(&mut bytes).map_err(|e| bad(&e))?;
        if name.ends_with(".osu") {
            osu = String::from_utf8_lossy(&bytes).into_owned();
        } else if name == AUDIO_FILE {
            audio = bytes;
        } else if name.starts_with("bg.") {
            bg = Some((name, bytes));
        }
    }
    crate::etterna::songs::add(origin, &osu, shift, crate::etterna::songs::Audio::Bytes(AUDIO_FILE, &audio), bg, true)
}

// whether a running Etterna shows a new song by itself, or needs Ctrl+Q at song select
pub(crate) fn etterna_loads() -> Value {
    json!({ "loads": crate::etterna::locate().is_some_and(|r| crate::etterna::songs::loads_new(&r)) })
}

// plays of a cut stay in Hashi, a named one can't be told apart by its version
const LIST_FILE: &str = "cuts.json";

pub(crate) fn list(b: &Bridge) -> Vec<String> {
    std::fs::read(b.env.data_dir.join(LIST_FILE)).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
}

pub(crate) fn is_cut(b: &Bridge, md5: &str) -> bool {
    list(b).iter().any(|m| m == md5)
}

async fn remember_cut(b: &Bridge, md5: &str) {
    static WRITING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _writing = WRITING.lock().await;
    let file = b.env.data_dir.join(LIST_FILE);
    let mut list: Vec<String> = std::fs::read(&file).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
    if list.iter().any(|m| m == md5) {
        return;
    }
    list.push(md5.to_string());
    if let Err(e) = crate::write_json_file(&file, &json!(list)).await {
        log!("cut: couldn't save the list of cuts ({e})");
    }
}

pub(crate) fn clean_name(name: &str) -> String {
    name.chars().filter(|c| !c.is_control()).collect::<String>().trim().chars().take(80).collect()
}

struct Made {
    // how much later the map's time is in the cut, at 1x
    shift: f64,
    md5: String,
    version: String,
    file: String,
    notes: usize,
}

pub(crate) struct Object {
    pub time: f64,
    pub end: f64,
    pub hold: bool,
    pub fields: Vec<String>,
}

impl Object {
    // the hit sample's file name, last in the last field, which a hold's end time shares
    pub fn sample_file(&self) -> Option<String> {
        let last = self.fields.last()?;
        let rest = if self.hold { last.split_once(':')?.1 } else { last.as_str() };
        rest.splitn(5, ':').nth(4).map(|f| f.trim().to_lowercase()).filter(|f| !f.is_empty())
    }
}

pub(crate) fn section<'a>(text: &'a str, name: &str) -> Vec<&'a str> {
    let head = format!("[{name}]");
    let mut inside = false;
    let mut out = vec![];
    for line in text.lines().map(|l| l.trim_end_matches('\r')) {
        if line.starts_with('[') {
            inside = line.trim() == head;
            continue;
        }
        if inside && !line.trim().is_empty() && !line.starts_with("//") {
            out.push(line);
        }
    }
    out
}

pub(crate) fn objects(text: &str) -> Vec<Object> {
    section(text, "HitObjects")
        .into_iter()
        .filter_map(|line| {
            // read as beatmap::parse_chart does, so the notes are the ones the page showed
            let fields: Vec<String> = line.split(',').map(|f| f.trim().to_string()).collect();
            if fields.len() < 5 {
                return None;
            }
            let time = parse_int(&fields[2]);
            if !time.is_finite() {
                return None;
            }
            let hold = parse_int(&fields[3]) as i64 & 128 != 0;
            let end = match fields.get(5).filter(|_| hold).map(|f| parse_int(f.split(':').next().unwrap_or(""))) {
                Some(e) if e.is_finite() && e != 0.0 => e,
                _ => time,
            };
            Some(Object { time, end, hold: hold && fields.len() >= 6, fields })
        })
        .collect()
}

#[derive(Clone)]
struct Point {
    time: f64,
    beat: f64,
    red: bool,
    fields: Vec<String>,
}

fn points(text: &str) -> Vec<Point> {
    let mut out: Vec<Point> = section(text, "TimingPoints")
        .into_iter()
        .filter_map(|line| {
            let fields: Vec<String> = line.split(',').map(|f| f.trim().to_string()).collect();
            let time = fields.first()?.parse::<f64>().ok()?;
            let beat = fields.get(1)?.parse::<f64>().ok()?;
            let red = fields.get(6).map_or(beat > 0.0, |x| x == "1") && beat > 0.0;
            Some(Point { time, beat, red, fields })
        })
        .collect();
    out.sort_by(|a, b| a.time.total_cmp(&b.time).then(b.red.cmp(&a.red)));
    out
}

fn most_common_beat(points: &[Point], end: f64) -> f64 {
    crate::practice::longest_beat(points.iter().filter(|p| p.red).map(|p| (p.time, p.beat)), end)
}

pub(crate) fn number(t: f64) -> String {
    let r = (t * 1000.0).round() / 1000.0;
    if r == r.trunc() { format!("{}", r as i64) } else { format!("{r}") }
}

// map_end and cut_end are where each one's last note ends, what osu! weighs beat lengths up to
#[allow(clippy::too_many_arguments)]
fn timing(points: &[Point], seg_a: f64, seg_b: f64, map_end: f64, cut_end: f64, speed: f64, shift: impl Fn(f64) -> f64) -> Result<Vec<String>, String> {
    let mut placed: Vec<Point> = vec![];
    let first_red = points.iter().rfind(|p| p.red && p.time <= seg_a).or(points.iter().find(|p| p.red)).ok_or("The map has no timing.")?;
    if first_red.time <= seg_a {
        // whole beats, to keep the beat phase. It can come out before 0, which osu! takes
        let at = shift(first_red.time + ((seg_a - first_red.time) / first_red.beat).floor() * first_red.beat);
        placed.push(Point { time: at, ..first_red.clone() });
        if let Some(g) = points.iter().rfind(|p| !p.red && p.time <= seg_a && p.time >= first_red.time) {
            placed.push(Point { time: at, ..g.clone() });
        }
    }
    placed.extend(points.iter().filter(|p| p.time > seg_a && p.time < seg_b).map(|p| Point { time: shift(p.time), ..p.clone() }));

    // the cut can have a different most common beat, rescale the greens to keep note velocity
    let ratio = most_common_beat(points, map_end) / most_common_beat(&placed, cut_end);
    let same = (ratio - 1.0).abs() < 1e-6;
    let mut lines = vec![];
    for (k, p) in placed.iter().enumerate() {
        let mut fields = p.fields.clone();
        fields[0] = number(p.time);
        if p.red && speed != 1.0 {
            fields[1] = format!("{}", p.beat / speed);
        }
        if !p.red && !same {
            fields[1] = number(p.beat / ratio);
        }
        lines.push(fields.join(","));
        let green_follows = placed.get(k + 1).is_some_and(|n| !n.red && (n.time - p.time).abs() < 0.5);
        if p.red && !same && !green_follows {
            let mut g = p.fields.clone();
            g.resize(8, "0".into());
            g[0] = number(p.time);
            g[1] = number(-100.0 / ratio);
            g[6] = "0".into();
            lines.push(g.join(","));
        }
    }
    Ok(lines)
}

#[allow(clippy::too_many_arguments)]
fn render(text: &str, src: &Source, from: f64, to: f64, name: Option<&str>, c: &crate::rate::Changes, out_dir: &Path) -> Result<Made, String> {
    let (speed, keep_pitch) = (c.rate, c.keep_pitch);
    let all = objects(text);
    let kept: Vec<&Object> = all.iter().filter(|o| o.time >= from && o.time <= to).collect();
    if kept.is_empty() {
        return Err("There are no notes in that stretch.".into());
    }
    let first = kept.iter().map(|o| o.time).fold(f64::MAX, f64::min);
    let last = kept.iter().map(|o| o.end).fold(f64::MIN, f64::max);
    // the lead, hold and fade last as long at any speed
    let seg_a = from.min(first - LEAD_MS * speed).max(0.0);
    let hold_until = to.max(last) + HOLD_MS * speed;
    let seg_b = hold_until + FADE_MS * speed;
    let mut pcm = decode(&src.audio, seg_a, seg_b)?;
    if speed != 1.0 {
        pcm = crate::rate::changed(&pcm, speed, keep_pitch);
    }
    let mut mix = Mix::new(pcm.rate, pcm.channels);
    mix.silence(START_SILENCE_MS);
    mix.stretched(&pcm, 1.0, (hold_until - seg_a) / speed);
    let shift = |t: f64| (t - seg_a) / speed + START_SILENCE_MS;

    let hit_objects: Vec<String> = kept
        .iter()
        .map(|o| {
            let mut f = o.fields.clone();
            f[2] = format!("{}", shift(o.time).round() as i64);
            if o.hold {
                let tail = f[5].split_once(':').map_or(String::new(), |(_, r)| format!(":{r}"));
                f[5] = format!("{}{tail}", shift(o.end).round() as i64);
            }
            f.join(",")
        })
        .collect();
    let map_end = all.iter().map(|o| o.end).fold(0.0, f64::max);
    let timing_lines = timing(&points(text), seg_a, seg_b, map_end, shift(last), speed, shift)?;

    let meta = |k: &str| general_value(text, k).unwrap_or_default();
    let clock = |ms: f64| {
        let s = (ms / 1000.0).max(0.0) as u64;
        format!("{}:{:02}", s / 60, s % 60)
    };
    let last_head = kept.iter().map(|o| o.time).fold(f64::MIN, f64::max);
    let version = name.map_or_else(|| format!("{} cut {}-{}{}", meta("Version"), clock(first), clock(last_head), crate::rate::changes_name(c)).trim_start().to_string(), String::from);
    let difficulty = section(text, "Difficulty")
        .into_iter()
        .map(|l| match (l.split_once(':').map(|(k, _)| k.trim()), c.od, c.hp) {
            (Some("OverallDifficulty"), Some(od), _) => format!("OverallDifficulty:{}", number(od)),
            (Some("HPDrainRate"), _, Some(hp)) => format!("HPDrainRate:{}", number(hp)),
            _ => l.to_string(),
        })
        .collect::<Vec<_>>()
        .join("\n");
    let bg = background(src);
    let bg_name = bg.as_ref().map(|(n, _)| n.clone());
    let osu = format!(
        "osu file format v14\n\n[General]\nAudioFilename: {AUDIO_FILE}\nAudioLeadIn: 0\nPreviewTime: -1\nCountdown: 0\nSampleSet: {}\nStackLeniency: 0.7\nMode: 3\nLetterboxInBreaks: 0\nSpecialStyle: {}\nWidescreenStoryboard: 0\n\n\
         [Metadata]\nTitle:{}\nTitleUnicode:{}\nArtist:{}\nArtistUnicode:{}\nCreator:{}\nVersion:{version}\nSource:{}\nTags:hashi-cut\nBeatmapID:0\nBeatmapSetID:-1\n\n\
         [Difficulty]\n{difficulty}\n\n\
         [Events]\n//Background and Video events\n{}//Break Periods\n//Storyboard Layer 0 (Background)\n\n\
         [TimingPoints]\n{}\n\n\n[HitObjects]\n{}\n",
        or(meta("SampleSet"), "Normal".into()),
        or(meta("SpecialStyle"), "0".into()),
        meta("Title"),
        or(meta("TitleUnicode"), meta("Title")),
        meta("Artist"),
        or(meta("ArtistUnicode"), meta("Artist")),
        meta("Creator"),
        meta("Source"),
        bg_name.as_ref().map_or(String::new(), |n| format!("0,0,\"{n}\",0,0\n")),
        timing_lines.join("\n"),
        hit_objects.join("\n"),
    );
    // on the cut, so each column's last note in it stays a tap, and after the rate like a whole map's
    let osu = match c.full_ln {
        Some(gap) => crate::rate::full_ln(&osu, gap),
        None => osu,
    };
    let md5 = crate::replays::md5_hex(osu.as_bytes());
    let name = sanitize(&format!("{} - {} ({}) [{}]", meta("Artist"), meta("Title"), meta("Creator"), version));
    let stem: String = sanitize(&format!("{} - {}", meta("Artist"), meta("Title"))).chars().take(141).collect();
    let file = out_dir.join(format!("{} {}.osz", stem.trim_end(), &md5[..8]));
    let bad = |e: &dyn std::fmt::Display| format!("Couldn't write the map ({e}).");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&file).map_err(|e| bad(&e))?);
    let stored = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let deflated = zip::write::SimpleFileOptions::default();
    zip.start_file(format!("{name}.osu"), deflated).map_err(|e| bad(&e))?;
    zip.write_all(osu.as_bytes()).map_err(|e| bad(&e))?;
    zip.start_file(AUDIO_FILE, stored).map_err(|e| bad(&e))?;
    mix.write_ogg(&pcm, &mut zip).map_err(|e| bad(&e))?;
    if let Some((n, bytes)) = &bg {
        zip.start_file(n, stored).map_err(|e| bad(&e))?;
        zip.write_all(bytes).map_err(|e| bad(&e))?;
    }
    let named: Vec<String> = kept.iter().filter_map(|o| o.sample_file()).collect();
    add_samples(&mut zip, src, &named, AUDIO_FILE).map_err(|e| bad(&e))?;
    zip.finish().map_err(|e| bad(&e))?;
    Ok(Made { shift: START_SILENCE_MS - seg_a, md5, version, file: file.to_string_lossy().into_owned(), notes: kept.len() })
}

// by its bytes, lazer's files have no extension
pub(crate) fn background(src: &Source) -> Option<(String, Vec<u8>)> {
    let p = src.background.as_ref().filter(|p| std::fs::metadata(p).is_ok_and(|m| m.len() <= crate::MAX_IMAGE_BYTES))?;
    let bytes = std::fs::read(p).ok()?;
    let ext = match crate::replays::sniff_image(&bytes)? {
        "image/png" => "png",
        "image/bmp" => "bmp",
        _ => "jpg",
    };
    Some((format!("bg.{ext}"), bytes))
}

// named are lowercase file names the notes ask for
pub(crate) fn add_samples(zip: &mut zip::ZipWriter<std::fs::File>, src: &Source, named: &[String], audio_file: &str) -> zip::result::ZipResult<()> {
    // lazer stores set files by hash
    if src.lazer {
        return Ok(());
    }
    let stored = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let deflated = zip::write::SimpleFileOptions::default();
    let mut room = SAMPLES_MAX_BYTES;
    for (path, name) in samples(src.chart.parent().unwrap_or(Path::new(""))) {
        let lower = name.to_lowercase();
        if lower == audio_file || !(is_hitsound(&lower) || named.contains(&lower)) {
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else { continue };
        if bytes.len() as u64 > room {
            break;
        }
        room -= bytes.len() as u64;
        zip.start_file(&name, if lower.ends_with(".wav") { deflated } else { stored })?;
        zip.write_all(&bytes)?;
    }
    Ok(())
}

// soft-hitclap2.wav and the like. Anything else has to be named by a kept note: dan sets keep their
// other songs in the same folder
fn is_hitsound(name: &str) -> bool {
    let Some((stem, _)) = name.rsplit_once('.') else { return false };
    let Some((set, rest)) = stem.split_once('-') else { return false };
    let kind = rest.trim_end_matches(|c: char| c.is_ascii_digit());
    ["normal", "soft", "drum"].contains(&set) && ["hitnormal", "hitwhistle", "hitfinish", "hitclap", "slidertick", "sliderslide", "sliderwhistle"].contains(&kind)
}

fn samples(dir: &Path) -> Vec<(PathBuf, String)> {
    let Ok(entries) = std::fs::read_dir(dir) else { return vec![] };
    let mut out: Vec<(PathBuf, String)> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let ext = Path::new(&name).extension()?.to_string_lossy().to_lowercase();
            ["wav", "ogg", "mp3"].contains(&ext.as_str()).then(|| (e.path(), name))
        })
        .collect();
    out.sort_by(|a, b| a.1.cmp(&b.1));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAP: &str = "osu file format v14\n\n[TimingPoints]\n0,500,4,1,0,60,1,0\n10000,-50,4,1,0,60,0,1\n20000,250,4,1,0,60,1,0\n\n[HitObjects]\n64,192,1000,1,0,0:0:0:0:\n64,192,21000,128,0,22000:0:0:0:0:\n";

    #[test]
    fn keeps_the_beat_and_the_scroll_speed() {
        let pts = points(MAP);
        // from 12.3 s: the red line moves to the last whole beat before it, the green stays in effect
        let shift = |t: f64| t - 12300.0 + START_SILENCE_MS;
        let lines = timing(&pts, 12300.0, 30000.0, 22000.0, shift(30000.0), 1.0, shift).unwrap();
        assert_eq!(lines[0], "700,500,4,1,0,60,1,0");
        // the cut's longest beat is 250 against the whole map's 500, so every speed doubles back
        assert_eq!(lines[1], "700,-25,4,1,0,60,0,1");
        assert_eq!(lines[2], "8700,250,4,1,0,60,1,0");
        assert_eq!(lines[3], "8700,-50,4,1,0,60,0,0");
        assert_eq!(lines.len(), 4);
    }

    #[test]
    fn a_faster_cut_shortens_red_beats_only() {
        let pts = points(MAP);
        let shift = |t: f64| (t - 12300.0) / 1.5 + START_SILENCE_MS;
        let lines = timing(&pts, 12300.0, 30000.0, 22000.0, shift(30000.0), 1.5, shift).unwrap();
        assert_eq!(lines[0], "800,333.3333333333333,4,1,0,60,1,0");
        assert_eq!(lines[1], "800,-25,4,1,0,60,0,1");
        assert_eq!(lines[2], "6133.333,166.66666666666666,4,1,0,60,1,0");
    }

    #[test]
    fn a_cut_takes_full_ln_od_and_hp() {
        let dir = std::env::temp_dir().join(format!("hashi-cut-changes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let map = "osu file format v14\n\n[General]\nAudioFilename: song.ogg\nMode: 3\n\n[Metadata]\nVersion:Hard\n\n[Difficulty]\nHPDrainRate:8\nCircleSize:4\nOverallDifficulty:8\n\n\
            [TimingPoints]\n0,400,4,1,0,60,1,0\n\n[HitObjects]\n64,192,2000,1,0,0:0:0:0:\n64,192,2400,1,0,0:0:0:0:\n64,192,2800,1,0,0:0:0:0:\n64,192,9000,1,0,0:0:0:0:\n";
        let chart = dir.join("map.osu");
        std::fs::write(&chart, map).unwrap();
        let audio = dir.join("song.ogg");
        let mut ogg = crate::practice::Ogg::new(44100, 1, std::fs::File::create(&audio).unwrap()).unwrap();
        ogg.put(&vec![0.0; 44100 * 12]).unwrap();
        ogg.finish().unwrap();
        let src = Source { md5: String::new(), chart, audio, background: None, lazer: false, etterna: None };
        let c = crate::rate::Changes { rate: 1.0, keep_pitch: true, full_ln: Some(crate::rate::Gap::Snap(4.0)), od: Some(9.0), hp: None };
        let made = render(map, &src, 2000.0, 3000.0, None, &c, &dir).unwrap();
        assert_eq!(made.version, "Hard cut 0:02-0:02 FLN OD9");
        let mut zip = zip::ZipArchive::new(std::fs::File::open(&made.file).unwrap()).unwrap();
        let name = (0..zip.len()).map(|i| zip.by_index(i).unwrap().name().to_string()).find(|n| n.ends_with(".osu")).unwrap();
        let mut osu = String::new();
        std::io::Read::read_to_string(&mut zip.by_name(&name).unwrap(), &mut osu).unwrap();
        assert!(osu.contains("OverallDifficulty:9\n") && osu.contains("HPDrainRate:8\n"), "{osu}");
        let notes = crate::beatmap::parse_chart(&osu).unwrap().notes;
        // held to 1/4 of a beat before the next, the cut's last note stays a tap though the map goes on
        let held: Vec<bool> = notes.iter().map(|n| n.end_time > n.time).collect();
        assert_eq!(held, [true, true, false]);
        assert_eq!(notes[0].end_time - notes[0].time, 300.0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_cut_of_one_tempo_is_left_as_it_was() {
        let pts = points(MAP);
        let lines = timing(&pts, 500.0, 9000.0, 22000.0, 9000.0, 1.0, |t| t - 500.0 + START_SILENCE_MS).unwrap();
        assert_eq!(lines, ["1000,500,4,1,0,60,1,0"]);
    }

    // cuts a map on disk without opening osu!, from and to in seconds:
    // HASHI_CUT=<.osu> HASHI_FROM=60 HASHI_TO=90 HASHI_SPEED=1.3 cargo test -p mania-bridge-helper cut_real_map -- --ignored --nocapture
    #[test]
    #[ignore]
    fn cut_real_map() {
        use std::io::Read as _;
        let Some(osu) = std::env::var_os("HASHI_CUT").map(PathBuf::from) else { return };
        let secs = |k: &str, d: f64| std::env::var(k).ok().and_then(|v| v.parse::<f64>().ok()).unwrap_or(d) * 1000.0;
        let (from, to) = (secs("HASHI_FROM", 60.0), secs("HASHI_TO", 90.0));
        let text = std::fs::read_to_string(&osu).unwrap();
        let dir = osu.parent().unwrap();
        let audio = dir.join(general_value(&text, "AudioFilename").unwrap());
        let src = Source { md5: String::new(), chart: osu.clone(), audio, background: None, lazer: false, etterna: None };
        let out = std::env::temp_dir().join("hashi-cut-test");
        std::fs::create_dir_all(&out).unwrap();
        let speed: f64 = std::env::var("HASHI_SPEED").ok().and_then(|v| v.parse().ok()).unwrap_or(1.0);
        let made = render(&text, &src, from, to, std::env::var("HASHI_NAME").ok().as_deref(), &crate::rate::Changes { rate: speed, keep_pitch: true, full_ln: None, od: None, hp: None }, &out).unwrap();
        println!("made {} with {} notes: {}", made.version, made.notes, made.file);

        let mut zip = zip::ZipArchive::new(std::fs::File::open(&made.file).unwrap()).unwrap();
        let names: Vec<String> = zip.file_names().map(String::from).collect();
        println!("osz: {names:?}");
        let name = names.iter().find(|n| n.ends_with(".osu")).unwrap().clone();
        let mut cut = String::new();
        zip.by_name(&name).unwrap().read_to_string(&mut cut).unwrap();
        let before = crate::beatmap::parse_chart(&text).unwrap();
        let after = crate::beatmap::parse_chart(&cut).unwrap();
        let inside: Vec<_> = before.notes.iter().filter(|n| n.time >= from && n.time <= to).collect();
        assert_eq!(after.notes.len(), inside.len());
        let shift = after.notes[0].time - inside[0].time / speed;
        for (a, b) in after.notes.iter().zip(&inside) {
            assert_eq!(a.column, b.column);
            assert!((a.time - b.time / speed - shift).abs() <= 1.0);
            assert!(((a.end_time - a.time) - (b.end_time - b.time) / speed).abs() <= 1.0);
        }
        println!("first note at {} ms in the cut, {} ms in the map", after.notes[0].time, inside[0].time);
        println!("{}", cut.lines().skip_while(|l| *l != "[TimingPoints]").take_while(|l| *l != "[HitObjects]").collect::<Vec<_>>().join("\n"));
    }

    #[test]
    fn hold_keysounds_and_zero_length_holds() {
        let o = objects("[HitObjects]\n64,192,21000,128,0,21000:0:0:0:0:ln_kick.wav\n64,192,500,1,0,0:0:0:50:K.wav\n64,192,600.7,1,0,0:0:0:0:\n");
        assert!(o[0].hold && o[0].end == o[0].time);
        assert_eq!(o[0].sample_file().as_deref(), Some("ln_kick.wav"));
        assert_eq!(o[1].sample_file().as_deref(), Some("k.wav"));
        // whole milliseconds, as the page's notes have them
        assert_eq!(o[2].time, 600.0);
    }

    #[test]
    fn takes_hitsounds_but_not_songs() {
        assert!(is_hitsound("soft-hitclap2.wav"));
        assert!(is_hitsound("normal-hitnormal.ogg"));
        assert!(!is_hitsound("audio.mp3"));
        assert!(!is_hitsound("ln_zenith.mp3"));
        assert!(!is_hitsound("soft-hitclapper.wav"));
    }

    #[test]
    fn hold_ends_move_with_their_heads() {
        let o = objects(MAP);
        assert_eq!((o[1].time, o[1].end), (21000.0, 22000.0));
        assert_eq!(o.len(), 2);
    }
}
