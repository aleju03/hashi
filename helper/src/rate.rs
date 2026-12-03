use std::io::Write as _;
use std::path::Path;

use serde_json::{json, Value};

use crate::beatmap::parse_int;
use crate::cut::{number, Source};
use crate::practice::{decode, general_value, sanitize, wav_header, Pcm};
use crate::log;

pub(crate) const SLOWEST: f64 = 0.5;
pub(crate) const FASTEST: f64 = 2.0;
pub(crate) const RANGE_ERROR: &str = "Pick a rate from 0.5x to 2x.";

// to 0.01x, None outside what the stretch handles
pub(crate) fn checked(speed: f64) -> Option<f64> {
    let s = (speed * 100.0).round() / 100.0;
    (SLOWEST..=FASTEST).contains(&s).then_some(s)
}

// " 1.2x", nothing at 1x
pub(crate) fn suffix(speed: f64) -> String {
    if speed == 1.0 { String::new() } else { format!(" {}x", number(speed)) }
}

// What a new difficulty changes: the rate, every note held to the next (full LN), OD and HP
pub(crate) struct Changes {
    pub rate: f64,
    pub keep_pitch: bool,
    pub full_ln: Option<Gap>,
    pub od: Option<f64>,
    pub hp: Option<f64>,
}

// how long before the next note in its column a full LN lets go
#[derive(Clone, Copy, Debug)]
pub(crate) enum Gap {
    // that part of a beat, 4 being a 1/4
    Snap(f64),
    Ms(f64),
}

// how long nothing has to happen, in beats, for a full LN to take it as a break
const BREAK_BEATS: f64 = 4.0;

pub(crate) const SNAPS: [f64; 8] = [1.0, 2.0, 3.0, 4.0, 6.0, 8.0, 12.0, 16.0];
pub(crate) const GAP_MS_MAX: f64 = 300.0;

impl Gap {
    // "snap:4" or "ms:30"
    pub(crate) fn parse(s: &str) -> Option<Gap> {
        let (kind, v) = s.split_once(':')?;
        let v: f64 = v.parse().ok().filter(|v: &f64| v.is_finite())?;
        match kind {
            "snap" => SNAPS.contains(&v).then_some(Gap::Snap(v)),
            "ms" => (0.0..=GAP_MS_MAX).contains(&v).then_some(Gap::Ms(v.round())),
            _ => None,
        }
    }
}

// OD and HP to a tenth, as osu!'s editor sets them
pub(crate) fn stat(v: f64) -> Option<f64> {
    let v = (v * 10.0).round() / 10.0;
    (0.0..=10.0).contains(&v).then_some(v)
}

pub(crate) fn changes_name(c: &Changes) -> String {
    let mut out = rate_name(c.rate, c.keep_pitch);
    if c.full_ln.is_some() {
        out.push_str(" FLN");
    }
    if let Some(od) = c.od {
        out.push_str(&format!(" OD{}", number(od)));
    }
    if let Some(hp) = c.hp {
        out.push_str(&format!(" HP{}", number(hp)));
    }
    out
}

// both pitches of one rate can sit in the same set, so the changed one is named apart
fn rate_name(speed: f64, keep_pitch: bool) -> String {
    let changed = match (keep_pitch, speed > 1.0) {
        (true, _) => "",
        (false, true) => " NC",
        (false, false) => " DC",
    };
    format!("{}{changed}", suffix(speed))
}

pub(crate) fn difficulty_value(text: &str, key: &str) -> Option<String> {
    crate::cut::section(text, "Difficulty").into_iter().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        (k.trim() == key).then(|| v.trim().to_string())
    })
}

pub(crate) async fn make(md5: &str, c: Changes, name: Option<String>) -> (u16, Value) {
    let Some(src) = crate::cut::source(md5) else { return (404, json!({ "error": "This map isn't open here anymore. Open it again." })) };
    // lazer keeps set files by hash, nothing can be added beside them
    if src.lazer {
        return (422, json!({ "error": "Use Rate Adjust in lazer." }));
    }
    let Some(rate) = checked(c.rate) else { return (400, json!({ "error": RANGE_ERROR })) };
    let c = Changes { rate, ..c };
    // Etterna has rates of its own, and nothing for OD or HP
    if src.etterna.is_some() && (rate != 1.0 || c.od.is_some() || c.hp.is_some()) {
        return (400, json!({ "error": "Only full LN and cuts are made for Etterna." }));
    }
    if rate == 1.0 && c.full_ln.is_none() && c.od.is_none() && c.hp.is_none() {
        return (400, json!({ "error": "Change the rate, OD or HP, or turn on full LN." }));
    }
    let bytes = match crate::read_capped(&src.chart, crate::MAX_CHART_BYTES).await {
        Ok(b) if crate::replays::md5_hex(&b) == src.md5 => b,
        _ => return (409, json!({ "error": "The map changed since it was opened here. Open it again." })),
    };
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let src2 = src.clone();
    let made = tokio::task::spawn_blocking(move || render(&text, &src2, &c, name.as_deref())).await.unwrap_or_else(|_| Err("Couldn't make the map.".into()));
    match made {
        Ok((version, file, md5)) if src.etterna.is_some() => {
            let src2 = src.clone();
            let added = tokio::task::spawn_blocking(move || {
                let osu = std::fs::read_to_string(&file).map_err(|e| format!("Couldn't make the song ({e})."))?;
                let _ = std::fs::remove_file(&file);
                let origin = src2.etterna.as_ref().ok_or("Not an Etterna chart.")?;
                crate::etterna::songs::add(origin, &osu, 0.0, crate::etterna::songs::Audio::File(&src2.audio), crate::cut::background(&src2), false)
            })
            .await
            .unwrap_or_else(|_| Err("Couldn't make the song.".into()));
            match added {
                Ok(dir) => {
                    log!("rate {version} made for Etterna");
                    (200, json!({ "version": version, "file": dir.to_string_lossy(), "md5": md5, "etterna": crate::cut::etterna_loads() }))
                }
                Err(e) => {
                    log!("rate: {e}");
                    (422, json!({ "error": e }))
                }
            }
        }
        Ok((version, file, md5)) => {
            log!("rate {version} made");
            (200, json!({ "version": version, "file": file, "md5": md5 }))
        }
        Err(e) => {
            log!("rate: {e}");
            (422, json!({ "error": e }))
        }
    }
}

// into the map's own folder, where osu! finds it with the set's other difficulties
fn render(text: &str, src: &Source, c: &Changes, name: Option<&str>) -> Result<(String, String, String), String> {
    let dir = src.chart.parent().ok_or("Couldn't find the map's folder.")?;
    let meta = |k: &str| general_value(text, k).unwrap_or_default();
    let rate = c.rate;
    let version = match name.map(crate::cut::clean_name).filter(|n| !n.is_empty()) {
        Some(n) => n,
        None => format!("{}{}", meta("Version"), changes_name(c)).trim_start().to_string(),
    };
    let song = src.audio.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "audio".into());
    // at 1x the song is the map's own
    let audio_file = (rate != 1.0).then(|| sanitize(&format!("{song}{}.wav", rate_name(rate, c.keep_pitch).to_lowercase())));
    let osu = rewrite(text, rate, &version, audio_file.as_deref(), c.od, c.hp);
    // after the rate, so a gap in ms is that long in the game
    let osu = match c.full_ln {
        Some(gap) => full_ln(&osu, gap),
        None => osu,
    };
    let md5 = crate::replays::md5_hex(osu.as_bytes());
    let bad = |e: &dyn std::fmt::Display| format!("Couldn't write the map ({e}).");

    let file = dir.join(format!("{}.osu", sanitize(&format!("{} - {} ({}) [{}]", meta("Artist"), meta("Title"), meta("Creator"), version))));
    if let Ok(there) = std::fs::read_to_string(&file) {
        if !general_value(&there, "Tags").is_some_and(|t| t.split_whitespace().any(|t| t == TAG)) {
            return Err(format!("This set already has a difficulty called “{version}”."));
        }
    }

    if let Some(audio_file) = audio_file {
        let audio = dir.join(&audio_file);
        let pcm = decode(&src.audio, 0.0, f64::INFINITY)?;
        let made = replace(&audio, |w| write_audio(&pcm, rate, c.keep_pitch, w));
        drop(pcm);
        // osu! holds the song it's playing open, and the one already there is the same rate of the same song
        if let Err(e) = made {
            if !audio.exists() {
                return Err(bad(&e));
            }
        }
    }
    replace(&file, |w| w.write_all(osu.as_bytes())).map_err(|e| bad(&e))?;
    Ok((version, file.to_string_lossy().into_owned(), md5))
}

const TAG: &str = "hashi-rate";

// written aside and moved in whole, so osu! never reads half a file
fn replace(path: &Path, write: impl FnOnce(&mut std::io::BufWriter<std::fs::File>) -> std::io::Result<()>) -> std::io::Result<()> {
    let mut aside = path.as_os_str().to_owned();
    aside.push(".hashi-part");
    let aside = std::path::PathBuf::from(aside);
    let done = (|| {
        let mut w = std::io::BufWriter::new(std::fs::File::create(&aside)?);
        write(&mut w)?;
        w.into_inner().map_err(|e| e.into_error())?.sync_all()?;
        std::fs::rename(&aside, path)
    })();
    if done.is_err() {
        let _ = std::fs::remove_file(&aside);
    }
    done
}

// Every note held until `gap` before the next note in its column, but never for less than half the
// way there, as lazer's Invert does. A long note is only ever made longer, and each column's last
// note stays as it is
pub(crate) fn full_ln(text: &str, gap: Gap) -> String {
    let keys = difficulty_value(text, "CircleSize").and_then(|v| v.parse::<f64>().ok()).map_or(4, |k| k.round().clamp(1.0, 18.0) as usize);
    // red lines, for how long a beat is where a note lets go
    let mut reds: Vec<(f64, f64)> = crate::cut::section(text, "TimingPoints")
        .into_iter()
        .filter_map(|l| {
            let f: Vec<&str> = l.split(',').map(str::trim).collect();
            let (time, beat) = (f.first()?.parse::<f64>().ok()?, f.get(1)?.parse::<f64>().ok()?);
            (beat > 0.0 && f.get(6).is_none_or(|x| *x == "1")).then_some((time, beat))
        })
        .collect();
    reds.sort_by(|a, b| a.0.total_cmp(&b.0));
    let beat_at = |t: f64| reds.iter().rev().find(|r| r.0 <= t).or(reds.first()).map_or(500.0, |r| r.1);

    struct Object {
        line: usize,
        column: usize,
        time: f64,
        end: Option<f64>,
    }
    let lines: Vec<&str> = text.lines().map(|l| l.trim_end_matches('\r')).collect();
    let mut section = "";
    let mut objects = vec![];
    for (i, line) in lines.iter().enumerate() {
        let head = line.trim();
        if head.starts_with('[') && head.ends_with(']') {
            section = head;
            continue;
        }
        if section != "[HitObjects]" || head.is_empty() {
            continue;
        }
        let f: Vec<&str> = line.split(',').map(str::trim).collect();
        if f.len() < 5 {
            continue;
        }
        let (x, time, kind) = (parse_int(f[0]), parse_int(f[2]), parse_int(f[3]) as i64);
        if !x.is_finite() || !time.is_finite() {
            continue;
        }
        let column = ((x * keys as f64 / 512.0).floor().max(0.0) as usize).min(keys - 1);
        let end = (kind & 128 != 0).then(|| f.get(5).map(|e| parse_int(e.split(':').next().unwrap_or(""))).filter(|e| e.is_finite())).flatten();
        objects.push(Object { line: i, column, time, end });
    }

    // breaks: a bar or more with nothing hit or held anywhere. A note before one stays as it is, as
    // a column's last does, rather than held through it
    let mut by_time: Vec<&Object> = objects.iter().collect();
    by_time.sort_by(|a, b| a.time.total_cmp(&b.time));
    let mut breaks: Vec<(f64, f64)> = vec![];
    let mut busy_until = f64::MIN;
    for o in &by_time {
        if busy_until > f64::MIN && o.time - busy_until >= BREAK_BEATS * beat_at(o.time) {
            breaks.push((busy_until, o.time));
        }
        busy_until = busy_until.max(o.end.unwrap_or(o.time));
    }

    let mut ends: std::collections::HashMap<usize, f64> = std::collections::HashMap::new();
    for column in 0..keys {
        let mut own: Vec<&Object> = objects.iter().filter(|o| o.column == column).collect();
        own.sort_by(|a, b| a.time.total_cmp(&b.time));
        for pair in own.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let room = b.time - a.time;
            if room <= 0.0 || breaks.iter().any(|&(from, to)| from >= a.time && to <= b.time) {
                continue;
            }
            let less = match gap {
                Gap::Snap(d) => beat_at(b.time) / d,
                Gap::Ms(ms) => ms,
            };
            let end = (a.time + (room / 2.0).max(room - less)).round();
            let end = a.end.map_or(end, |e| e.max(end));
            if end > a.time {
                ends.insert(a.line, end);
            }
        }
    }

    let mut out = String::with_capacity(text.len() + ends.len() * 8);
    for (i, line) in lines.iter().enumerate() {
        match ends.get(&i) {
            Some(end) => {
                let mut f: Vec<String> = line.split(',').map(|x| x.trim().to_string()).collect();
                let kind = parse_int(&f[3]) as i64;
                f[3] = ((kind & !(1 | 2 | 8)) | 128).to_string();
                let sample = match f.get(5) {
                    Some(x) if kind & 128 != 0 => x.split_once(':').map_or(String::new(), |(_, r)| r.to_string()),
                    Some(x) => x.clone(),
                    None => "0:0:0:0:".into(),
                };
                f.truncate(5);
                f.push(format!("{}:{sample}", *end as i64));
                out.push_str(&f.join(","));
            }
            None => out.push_str(line),
        }
        out.push('\n');
    }
    out
}

// every time in the map divided by the rate, the rest kept as it was. Without an audio file, the
// song stays the map's own
fn rewrite(text: &str, rate: f64, version: &str, audio_file: Option<&str>, od: Option<f64>, hp: Option<f64>) -> String {
    let at = |t: f64| t / rate;
    let whole = |s: &str| {
        let t = parse_int(s);
        t.is_finite().then(|| format!("{}", at(t).round() as i64))
    };
    let mut out = String::with_capacity(text.len());
    let mut section = String::new();
    for line in text.lines().map(|l| l.trim_end_matches('\r')) {
        let head = line.trim();
        if head.starts_with('[') && head.ends_with(']') {
            section = head[1..head.len() - 1].to_string();
            match section.as_str() {
                // bookmarks would be in the wrong places
                "Editor" if rate != 1.0 => {}
                "Events" if rate != 1.0 => {
                    out.push_str("[Events]\n");
                    out.push_str(&events(text, rate));
                }
                _ => {
                    out.push_str(head);
                    out.push('\n');
                }
            }
            continue;
        }
        let kept: Option<String> = match section.as_str() {
            "Editor" | "Events" if rate != 1.0 => None,
            "General" => match line.split_once(':').map(|(k, v)| (k.trim(), v.trim())) {
                Some(("AudioFilename", _)) if audio_file.is_some() => Some(format!("AudioFilename: {}", audio_file.unwrap_or_default())),
                Some((k @ ("AudioLeadIn" | "PreviewTime"), v)) => match whole(v) {
                    Some(t) if parse_int(v) > 0.0 => Some(format!("{k}: {t}")),
                    _ => Some(line.to_string()),
                },
                Some(("AudioHash", _)) => None,
                Some(("EditorBookmarks", _)) if rate != 1.0 => None,
                _ => Some(line.to_string()),
            },
            "Metadata" => match line.split_once(':').map(|(k, v)| (k.trim(), v.trim())) {
                Some(("Version", _)) => Some(format!("Version:{version}")),
                Some(("BeatmapID", _)) => Some("BeatmapID:0".into()),
                Some(("Tags", v)) => Some(if v.is_empty() { format!("Tags:{TAG}") } else { format!("Tags:{v} {TAG}") }),
                _ => Some(line.to_string()),
            },
            "Difficulty" => match line.split_once(':').map(|(k, _)| k.trim()) {
                Some("OverallDifficulty") if od.is_some() => od.map(|v| format!("OverallDifficulty:{}", number(v))),
                Some("HPDrainRate") if hp.is_some() => hp.map(|v| format!("HPDrainRate:{}", number(v))),
                _ => Some(line.to_string()),
            },
            "TimingPoints" => {
                let mut f: Vec<String> = line.split(',').map(|x| x.trim().to_string()).collect();
                match (f.first().and_then(|x| x.parse::<f64>().ok()), f.get(1).and_then(|x| x.parse::<f64>().ok())) {
                    (Some(time), Some(beat)) => {
                        f[0] = number(at(time));
                        // greens are multipliers of the red before them, which already moved
                        if f.get(6).map_or(beat > 0.0, |x| x == "1") && beat > 0.0 {
                            f[1] = format!("{}", beat / rate);
                        }
                        Some(f.join(","))
                    }
                    _ => Some(line.to_string()),
                }
            }
            "HitObjects" if !head.is_empty() => {
                let mut f: Vec<String> = line.split(',').map(|x| x.trim().to_string()).collect();
                match (f.len() >= 5).then(|| whole(&f[2])).flatten() {
                    Some(t) => {
                        f[2] = t;
                        if parse_int(&f[3]) as i64 & 128 != 0 && f.len() >= 6 {
                            let (end, tail) = f[5].split_once(':').map_or((f[5].clone(), String::new()), |(e, r)| (e.to_string(), format!(":{r}")));
                            if let Some(e) = whole(&end).filter(|_| parse_int(&end) != 0.0) {
                                f[5] = format!("{e}{tail}");
                            }
                        }
                        Some(f.join(","))
                    }
                    None => None,
                }
            }
            _ => Some(line.to_string()),
        };
        if let Some(l) = kept {
            out.push_str(&l);
            out.push('\n');
        }
    }
    out
}

// the background, breaks and storyboard sounds. A video or storyboard can't be sped up
fn events(text: &str, rate: f64) -> String {
    let mut bg = vec![];
    let mut breaks = vec![];
    let mut sounds = vec![];
    for line in crate::cut::section(text, "Events") {
        let mut f: Vec<String> = line.split(',').map(|x| x.trim().to_string()).collect();
        // whole, stable reads these as integers and drops the map's notes at a fraction
        let at = |s: &str| s.parse::<f64>().ok().map(|t| format!("{}", (t / rate).round() as i64));
        match f[0].as_str() {
            "0" | "Background" if f.len() >= 3 => bg.push(line.trim().to_string()),
            "2" | "Break" if f.len() >= 3 => {
                if let (Some(a), Some(b)) = (at(&f[1]), at(&f[2])) {
                    breaks.push(format!("2,{a},{b}"));
                }
            }
            "5" | "Sample" if f.len() >= 4 && !line.starts_with([' ', '_']) => {
                if let Some(t) = at(&f[1]) {
                    f[1] = t;
                    sounds.push(f.join(","));
                }
            }
            _ => {}
        }
    }
    let lines = |v: &[String]| v.iter().map(|l| format!("{l}\n")).collect::<String>();
    format!(
        "//Background and Video events\n{}//Break Periods\n{}//Storyboard Layer 0 (Background)\n//Storyboard Layer 1 (Fail)\n//Storyboard Layer 2 (Pass)\n//Storyboard Layer 3 (Foreground)\n//Storyboard Sound Samples\n{}\n",
        lines(&bg),
        lines(&breaks),
        lines(&sounds),
    )
}

fn write_audio(pcm: &Pcm, rate: f64, keep_pitch: bool, w: &mut impl std::io::Write) -> std::io::Result<()> {
    let frames = (pcm.frames() as f64 / rate).round() as usize;
    w.write_all(&wav_header(pcm.rate, pcm.channels, frames))?;
    let mut sink = Sink { w, left: frames * pcm.channels, buf: Vec::with_capacity(1 << 16) };
    produce(pcm, rate, keep_pitch, |s| sink.put(s))?;
    sink.finish()
}

fn produce(pcm: &Pcm, rate: f64, keep_pitch: bool, out: impl FnMut(&[f32]) -> std::io::Result<bool>) -> std::io::Result<()> {
    if keep_pitch {
        stretch(pcm, rate, out)
    } else {
        resample(pcm, rate, out)
    }
}

// the whole of it in memory, for a cut or the cut page's preview
pub(crate) fn changed(pcm: &Pcm, rate: f64, keep_pitch: bool) -> Pcm {
    let total = (pcm.frames() as f64 / rate).round() as usize * pcm.channels;
    let mut samples: Vec<f32> = Vec::with_capacity(total);
    let _ = produce(pcm, rate, keep_pitch, |s| {
        let n = s.len().min(total - samples.len());
        samples.extend_from_slice(&s[..n]);
        Ok(samples.len() < total)
    });
    samples.resize(total, 0.0);
    Pcm { rate: pcm.rate, channels: pcm.channels, samples }
}

// takes exactly the header's length, padding with silence
struct Sink<'a, W: std::io::Write> {
    w: &'a mut W,
    left: usize,
    buf: Vec<u8>,
}

impl<W: std::io::Write> Sink<'_, W> {
    fn put(&mut self, s: &[f32]) -> std::io::Result<bool> {
        let n = s.len().min(self.left);
        for &x in &s[..n] {
            self.buf.extend_from_slice(&((x.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
        }
        self.left -= n;
        if self.buf.len() >= 1 << 16 {
            self.w.write_all(&self.buf)?;
            self.buf.clear();
        }
        Ok(self.left > 0)
    }

    fn finish(mut self) -> std::io::Result<()> {
        while self.left > 0 {
            let n = self.left.min(4096);
            self.put(&[0.0; 4096][..n])?;
        }
        self.w.write_all(&self.buf)
    }
}

// WSOLA, what SoundTouch does for osu!'s DT and HT: pieces of the song at its own speed, each placed where it
// lines up best with the one before, overlapping and crossfaded. Lengths are SoundTouch's automatic ones
fn stretch(src: &Pcm, tempo: f64, mut out: impl FnMut(&[f32]) -> std::io::Result<bool>) -> std::io::Result<()> {
    let ch = src.channels.max(1);
    let n = src.frames() as isize;
    let ms = |m: f64| ((m * src.rate as f64 / 1000.0).round() as usize).max(1);
    let k = ((tempo - 0.5) / 1.5).clamp(0.0, 1.0);
    let overlap = ms(8.0);
    let hop = ms(90.0 - 50.0 * k).max(2 * overlap) - overlap;
    let seek = ms(20.0 - 5.0 * k) as isize;
    let mono: Vec<f32> = src.samples.chunks(ch).map(|f| f.iter().sum::<f32>() / ch as f32).collect();
    let mono_at = |i: isize| if (0..n).contains(&i) { mono[i as usize] } else { 0.0 };
    let at = |i: isize, c: usize| if (0..n).contains(&i) { src.samples[i as usize * ch + c] } else { 0.0 };
    let weight: Vec<f32> = (0..overlap).map(|i| (i * (overlap - i)) as f32).collect();
    let mut tail = vec![0.0f32; overlap * ch];
    let mut reference = vec![0.0f32; overlap];
    let mut block = vec![0.0f32; hop * ch];
    let score = |reference: &[f32], from: isize| {
        let (mut dot, mut energy) = (0.0f32, 1e-9f32);
        for (i, r) in reference.iter().enumerate() {
            let x = mono_at(from + i as isize);
            dot += r * x;
            energy += x * x;
        }
        dot / energy.sqrt()
    };
    for step in 0.. {
        // centred so the piece's middle sits where the song would be, as early as late on average
        let nominal = (step as f64 * hop as f64 * tempo + (tempo - 1.0) * hop as f64 / 2.0).round() as isize;
        let mut best = (score(&reference, nominal), nominal);
        let look = |best: &mut (f32, isize), from: isize| {
            let s = score(&reference, from);
            if s > best.0 {
                *best = (s, from);
            }
        };
        for o in (-seek / 2..=seek / 2).step_by(4) {
            look(&mut best, nominal + o);
        }
        let coarse = best.1;
        for o in -3..=3 {
            look(&mut best, coarse + o);
        }
        let start = best.1;
        for j in 0..overlap {
            let w = (j as f32 + 0.5) / overlap as f32;
            for c in 0..ch {
                block[j * ch + c] = tail[j * ch + c] * (1.0 - w) + at(start + j as isize, c) * w;
            }
        }
        for j in overlap..hop {
            for c in 0..ch {
                block[j * ch + c] = at(start + j as isize, c);
            }
        }
        for j in 0..overlap {
            let i = start + (hop + j) as isize;
            for c in 0..ch {
                tail[j * ch + c] = at(i, c);
            }
            reference[j] = mono_at(i) * weight[j];
        }
        if !out(&block)? {
            break;
        }
    }
    Ok(())
}

// played faster or slower like a record, through a windowed sinc so a speed-up doesn't alias
fn resample(src: &Pcm, factor: f64, mut out: impl FnMut(&[f32]) -> std::io::Result<bool>) -> std::io::Result<()> {
    const HALF: isize = 16;
    const PHASES: usize = 256;
    let ch = src.channels.max(1);
    let n = src.frames() as isize;
    let cutoff = 0.95 * (1.0 / factor).min(1.0);
    let table: Vec<Vec<f32>> = (0..=PHASES)
        .map(|p| {
            let frac = p as f64 / PHASES as f64;
            let row: Vec<f64> = (1 - HALF..=HALF)
                .map(|t| {
                    let x = t as f64 - frac;
                    let sinc = if x.abs() < 1e-9 { 1.0 } else { (std::f64::consts::PI * cutoff * x).sin() / (std::f64::consts::PI * cutoff * x) };
                    let u = x / HALF as f64;
                    let window = if u.abs() >= 1.0 { 0.0 } else { 0.42 + 0.5 * (std::f64::consts::PI * u).cos() + 0.08 * (2.0 * std::f64::consts::PI * u).cos() };
                    sinc * window
                })
                .collect();
            let sum: f64 = row.iter().sum();
            row.iter().map(|w| (w / sum) as f32).collect()
        })
        .collect();
    let mut block = vec![0.0f32; 4096 * ch];
    let mut i = 0usize;
    loop {
        for frame in block.chunks_mut(ch) {
            let pos = i as f64 * factor;
            let k = pos.floor() as isize;
            let row = &table[((pos - k as f64) * PHASES as f64).round() as usize];
            for (c, s) in frame.iter_mut().enumerate() {
                *s = 0.0;
                for (t, w) in row.iter().enumerate() {
                    let at = k + 1 - HALF + t as isize;
                    if (0..n).contains(&at) {
                        *s += w * src.samples[at as usize * ch + c];
                    }
                }
            }
            i += 1;
        }
        if !out(&block)? {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAP: &str = "osu file format v14\n\n[General]\nAudioFilename: song.mp3\nAudioLeadIn: 0\nPreviewTime: 30000\nMode: 3\n\n[Editor]\nBookmarks: 1000,2000\n\n\
        [Metadata]\nTitle:Song\nArtist:Someone\nVersion:Insane\nTags:fast\nBeatmapID:123\nBeatmapSetID:45\n\n[Difficulty]\nOverallDifficulty:8\n\n\
        [Events]\n//Background and Video events\n0,0,\"bg.jpg\",0,0\nVideo,0,\"v.mp4\"\n//Break Periods\n2,6001,9000\nSprite,Background,Centre,\"x.png\",320,240\n F,0,0,1000,1\nSample,12000,0,\"kick.wav\",70\n\n\
        [TimingPoints]\n600,500,4,1,0,60,1,0\n3000,-50,4,1,0,60,0,0\n\n[HitObjects]\n64,192,600,1,0,0:0:0:0:\n192,192,1200,128,0,1800:0:0:0:0:ln.wav\n";

    #[test]
    fn moves_every_time_and_only_red_beats() {
        let osu = rewrite(MAP, 1.5, "Insane 1.5x", Some("song 1.5x.wav"), None, None);
        assert!(osu.contains("AudioFilename: song 1.5x.wav\n"));
        assert!(osu.contains("PreviewTime: 20000\n"));
        assert!(!osu.contains("Bookmarks"));
        assert!(osu.contains("Version:Insane 1.5x\nTags:fast hashi-rate\nBeatmapID:0\nBeatmapSetID:45\n"));
        assert!(osu.contains("0,0,\"bg.jpg\",0,0\n//Break Periods\n2,4001,6000\n"));
        assert!(!osu.contains("v.mp4") && !osu.contains("x.png") && !osu.contains(" F,"));
        assert!(osu.contains("Sample,8000,0,\"kick.wav\",70\n"));
        assert!(osu.contains("400,333.3333333333333,4,1,0,60,1,0\n2000,-50,4,1,0,60,0,0\n"));
        assert!(osu.contains("64,192,400,1,0,0:0:0:0:\n192,192,800,128,0,1200:0:0:0:0:ln.wav\n"));
        let chart = crate::beatmap::parse_chart(&osu).unwrap();
        assert_eq!(chart.notes.len(), 2);
        assert_eq!((chart.notes[1].time, chart.notes[1].end_time), (800.0, 1200.0));
    }

    #[test]
    fn holds_every_note_to_the_next() {
        let map = "[Difficulty]\nCircleSize:4\n\n[TimingPoints]\n0,400,4,1,0,60,1,0\n\n[HitObjects]\n\
            64,192,0,1,0,0:0:0:0:\n64,192,400,5,2,0:0:0:0:\n64,192,420,1,0,0:0:0:0:\n192,192,0,128,0,100:0:0:0:0:\n192,192,1000,1,0,0:0:0:0:\n448,192,0,1,0\n";
        let osu = full_ln(map, Gap::Snap(4.0));
        // 1/4 of a 400 ms beat short of the next, but at least half way
        assert!(osu.contains("64,192,0,128,0,300:0:0:0:0:\n64,192,400,132,2,410:0:0:0:0:\n64,192,420,1,0,0:0:0:0:\n"));
        assert!(osu.contains("192,192,0,128,0,900:0:0:0:0:\n192,192,1000,1,0,0:0:0:0:\n448,192,0,1,0\n"));
        let ms = full_ln(map, Gap::Ms(30.0));
        assert!(ms.contains("64,192,0,128,0,370:0:0:0:0:\n"));
        let osu = rewrite(&osu, 1.0, "Insane FLN OD9", None, Some(9.0), None);
        assert!(osu.contains("CircleSize:4\n"));
        let chart = crate::beatmap::parse_chart(&format!("[General]\nMode: 3\n\n{osu}")).unwrap();
        assert_eq!(chart.notes.iter().filter(|n| n.end_time > n.time).count(), 3);
    }

    #[test]
    fn lets_go_before_a_break() {
        // 500 ms beats: 1000 to 3000 is a bar of nothing, 3000 to 3800 isn't
        let map = "[Difficulty]\nCircleSize:4\n\n[TimingPoints]\n0,500,4,1,0,60,1,0\n\n[HitObjects]\n\
            64,192,0,1,0,0:0:0:0:\n64,192,1000,1,0,0:0:0:0:\n64,192,3000,1,0,0:0:0:0:\n64,192,3800,1,0,0:0:0:0:\n";
        let osu = full_ln(map, Gap::Snap(4.0));
        assert!(osu.contains("64,192,0,128,0,875:0:0:0:0:\n64,192,1000,1,0,0:0:0:0:\n64,192,3000,128,0,3675:0:0:0:0:\n"), "{osu}");
    }

    #[test]
    fn keeps_the_song_and_sets_od_and_hp_at_1x() {
        let osu = rewrite(MAP, 1.0, "Insane OD9 HP7", None, Some(9.0), Some(7.0));
        assert!(osu.contains("AudioFilename: song.mp3\n"));
        assert!(osu.contains("OverallDifficulty:9\n"));
        assert!(osu.contains("Video,0,\"v.mp4\"\n") && osu.contains("Bookmarks: 1000,2000\n"));
        assert!(osu.contains("64,192,600,1,0,0:0:0:0:\n"));
    }

    #[test]
    fn names_the_mod() {
        assert_eq!(suffix(1.2), " 1.2x");
        assert_eq!(suffix(1.0), "");
        assert_eq!(rate_name(1.2, true), " 1.2x");
        assert_eq!(rate_name(1.2, false), " 1.2x NC");
        assert_eq!(rate_name(0.8, false), " 0.8x DC");
    }

    #[test]
    fn joins_the_set() {
        let dir = std::env::temp_dir().join(format!("hashi-rate-set-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let chart = dir.join("map.osu");
        std::fs::write(&chart, MAP).unwrap();
        let audio = dir.join("song.wav");
        let pcm = clicks(44100, &[600.0, 1200.0], 3000.0);
        let mut wav = Vec::new();
        write_audio(&pcm, 1.0, true, &mut wav).unwrap();
        std::fs::write(&audio, wav).unwrap();
        let src = Source { md5: String::new(), chart, audio, background: None, lazer: false, etterna: None };

        let (version, file, _) = render(MAP, &src, &at(1.5, false), None).unwrap();
        assert_eq!(version, "Insane 1.5x NC");
        assert_eq!(Path::new(&file), dir.join("Someone - Song () [Insane 1.5x NC].osu"));
        assert!(dir.join("song 1.5x nc.wav").is_file());
        // made again, it replaces its own copy
        render(MAP, &src, &at(1.5, false), None).unwrap();
        let names: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        assert_eq!(names.len(), 4, "{names:?}");

        // never over a difficulty it didn't make
        std::fs::write(dir.join("Someone - Song () [Insane 1.5x].osu"), "osu file format v14\n[Metadata]\nTags:fast\n").unwrap();
        assert!(render(MAP, &src, &at(1.5, true), None).unwrap_err().contains("already"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn at(rate: f64, keep_pitch: bool) -> Changes {
        Changes { rate, keep_pitch, full_ln: None, od: None, hp: None }
    }

    #[test]
    fn a_1x_change_keeps_the_song() {
        let dir = std::env::temp_dir().join(format!("hashi-rate-1x-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let chart = dir.join("map.osu");
        std::fs::write(&chart, MAP).unwrap();
        let src = Source { md5: String::new(), chart, audio: dir.join("song.mp3"), background: None, lazer: false, etterna: None };
        let c = Changes { rate: 1.0, keep_pitch: true, full_ln: Some(Gap::Snap(4.0)), od: Some(9.5), hp: None };
        let (version, file, _) = render(MAP, &src, &c, None).unwrap();
        assert_eq!(version, "Insane FLN OD9.5");
        assert!(std::fs::read_to_string(&file).unwrap().contains("AudioFilename: song.mp3\n"));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn clicks(rate: u32, at_ms: &[f64], len_ms: f64) -> Pcm {
        let frames = (len_ms / 1000.0 * rate as f64) as usize;
        let mut samples = vec![0.0f32; frames * 2];
        // a decaying tone, like a drum hit
        for &t in at_ms {
            let start = (t / 1000.0 * rate as f64) as usize;
            let len = rate as usize / 12;
            for i in 0..len {
                let v = (i as f32 * 0.07).sin() * 0.8 * (-(i as f32) / (len as f32 / 5.0)).exp();
                samples[(start + i) * 2] = v;
                samples[(start + i) * 2 + 1] = v;
            }
        }
        Pcm { rate, channels: 2, samples }
    }

    fn onsets(wav: &[u8], channels: usize, rate: u32) -> Vec<f64> {
        let s: Vec<f32> = wav[44..].chunks(2 * channels).map(|f| i16::from_le_bytes([f[0], f[1]]) as f32 / 32767.0).collect();
        let mut found = vec![];
        let mut quiet_until = 0;
        for (i, x) in s.iter().enumerate() {
            if i >= quiet_until && x.abs() > 0.2 {
                found.push(i as f64 * 1000.0 / rate as f64);
                quiet_until = i + rate as usize / 5;
            }
        }
        found
    }

    #[test]
    fn the_song_stays_on_the_notes() {
        let times: Vec<f64> = (0..40).map(|k| 500.0 + k as f64 * 437.0).collect();
        let pcm = clicks(44100, &times, 18500.0);
        for &(rate, keep) in &[(1.5, true), (1.2, true), (0.75, true), (1.5, false), (0.75, false)] {
            let mut wav = vec![];
            write_audio(&pcm, rate, keep, &mut wav).unwrap();
            let frames = (wav.len() - 44) / 4;
            assert_eq!(frames, (pcm.frames() as f64 / rate).round() as usize);
            let heard = onsets(&wav, 2, 44100);
            assert_eq!(heard.len(), times.len(), "{rate} {keep}");
            let off: Vec<f64> = heard.iter().zip(&times).map(|(h, t)| h - t / rate).collect();
            let worst = off.iter().fold(0.0f64, |m, x| m.max(x.abs()));
            println!("{rate}x keep pitch {keep}: worst {worst:.1} ms, mean {:.1} ms", off.iter().sum::<f64>() / off.len() as f64);
            // a piece of the stretch can land up to half a seek early or late
            assert!(worst < 15.0, "{rate}x keep pitch {keep}: off by {worst:.1} ms");
        }
    }

    // makes a rate beside a map on disk:
    // HASHI_RATE=<.osu> HASHI_SPEED=1.3 HASHI_PITCH=keep HASHI_FLN=snap:4 cargo test -p mania-bridge-helper rate_real_map -- --ignored --nocapture
    #[test]
    #[ignore]
    fn rate_real_map() {
        let Some(osu) = std::env::var_os("HASHI_RATE").map(std::path::PathBuf::from) else { return };
        let rate: f64 = std::env::var("HASHI_SPEED").ok().and_then(|v| v.parse().ok()).unwrap_or(1.3);
        let keep = std::env::var("HASHI_PITCH").map_or(true, |v| v == "keep");
        let text = std::fs::read_to_string(&osu).unwrap();
        let audio = osu.parent().unwrap().join(general_value(&text, "AudioFilename").unwrap());
        let src = Source { md5: String::new(), chart: osu.clone(), audio, background: None, lazer: false, etterna: None };
        let started = std::time::Instant::now();
        let full_ln = std::env::var("HASHI_FLN").ok().and_then(|g| Gap::parse(&g));
        let (version, file, _) = render(&text, &src, &Changes { full_ln, ..at(rate, keep) }, None).unwrap();
        println!("made {version} in {:?}: {file}", started.elapsed());
    }
}
