// an Etterna chart, from a .sm, .ssc or .dwi, as an osu!mania .osu with the same notes at the same
// times, read the way Etterna's own loaders read them. Made from the file alone, so a chart always
// comes out as the same .osu, with the same md5

pub(crate) struct Wanted<'a> {
    pub keys: usize,
    // Etterna's name for it: Beginner, Easy, Medium, Hard, Challenge or Edit
    pub difficulty: &'a str,
    pub meter: i64,
}

#[derive(Default, Clone)]
struct Timing {
    // Etterna's beat 0 offset: beat 0 is this many seconds before the song starts
    offset: f64,
    bpms: Vec<(f64, f64)>,
    stops: Vec<(f64, f64)>,
    delays: Vec<(f64, f64)>,
    // (beat, length in beats)
    warps: Vec<(f64, f64)>,
    fakes: Vec<(f64, f64)>,
}

#[derive(Default)]
struct Song {
    title: String,
    subtitle: String,
    title_latin: String,
    artist: String,
    artist_latin: String,
    credit: String,
    music: String,
    timing: Timing,
}

enum Body {
    // .sm and .ssc: measures of rows of note characters
    Rows(String),
    // .dwi: a step string for each pad
    Dwi(String, String),
}

struct Chart {
    keys: usize,
    difficulty: &'static str,
    description: String,
    credit: String,
    meter: i64,
    body: Body,
    timing: Timing,
}

// (column, beat, the beat a hold ends on)
type Note = (usize, f64, Option<f64>);
type Grid = Vec<std::collections::BTreeMap<i64, bool>>;

// a row of the chart to its time in ms, as the .osu made from it places the notes
pub(crate) struct RowClock(Timing);

impl RowClock {
    pub(crate) fn ms(&self, r: i64) -> f64 {
        self.0.time(row(r as f64 / 48.0)) * 1000.0
    }
}

pub(crate) fn row_clock(text: &str, extension: &str, want: &Wanted) -> Option<RowClock> {
    picked(text, extension, want).map(|(_, chart)| RowClock(chart.timing))
}

pub(crate) fn to_osu(text: &str, extension: &str, want: &Wanted) -> Option<String> {
    let (song, chart) = picked(text, extension, want)?;
    let notes = timed(&chart);
    if notes.is_empty() {
        return None;
    }
    Some(osu(&song, &chart, &notes, &mines(&chart)))
}

// the chart as played, modifiers applied, from the notes Etterna loaded: per track (row,
// TapNoteType, length in rows) on the chart's own timing. With no modifiers it's to_osu's to the byte
pub(crate) fn played_osu(text: &str, extension: &str, want: &Wanted, tracks: &[Vec<(i64, u32, i64)>]) -> Option<String> {
    let (song, chart) = picked(text, extension, want)?;
    let t = &chart.timing;
    let beat = |r: i64| row(r as f64 / 48.0);
    let ms = |b: f64| (t.time(b) * 1000.0).round() as i64;
    let (mut notes, mut mines) = (vec![], vec![]);
    for (col, track) in tracks.iter().enumerate().take(chart.keys) {
        for &(r, kind, length) in track {
            let b = beat(r);
            if !t.judged(b) {
                continue;
            }
            match kind {
                1 | 5 => notes.push((col, ms(b), None)),
                2 => notes.push((col, ms(b), (length > 0).then(|| ms(beat(r + length))))),
                4 => mines.push((col, t.time(b) * 1000.0)),
                _ => {}
            }
        }
    }
    if notes.is_empty() {
        return None;
    }
    notes.sort_by_key(|n| (n.1, n.0));
    mines.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
    Some(osu(&song, &chart, &notes, &mines))
}

fn picked(text: &str, extension: &str, want: &Wanted) -> Option<(Song, Chart)> {
    let (song, charts) = if extension.eq_ignore_ascii_case("dwi") { dwi(text) } else { sm(text) };
    let mut fits: Vec<Chart> = charts.into_iter().filter(|c| c.keys == want.keys && c.difficulty.eq_ignore_ascii_case(want.difficulty)).collect();
    // several edits: the one at the meter Etterna shows
    let at = if fits.len() > 1 { fits.iter().position(|c| c.meter == want.meter).unwrap_or(0) } else { 0 };
    (at < fits.len()).then(|| (song, fits.swap_remove(at)))
}

// "#NAME:value;" pairs in order, with comments taken out
fn tags(text: &str) -> Vec<(String, String)> {
    let clean: String = text.lines().map(|l| l.split_once("//").map_or(l, |(a, _)| a)).collect::<Vec<_>>().join("\n");
    let mut out = vec![];
    let mut rest = clean.as_str();
    while let Some(at) = rest.find('#') {
        rest = &rest[at + 1..];
        let Some(colon) = rest.find(':') else { break };
        let name = rest[..colon].trim().to_ascii_uppercase();
        let after = &rest[colon + 1..];
        let end = after.find(';').unwrap_or(after.len());
        out.push((name, after[..end].trim().to_string()));
        rest = &after[end..];
    }
    out
}

fn song_tag(song: &mut Song, name: &str, value: &str) {
    let v = value.to_string();
    match name {
        "TITLE" => song.title = v,
        "SUBTITLE" => song.subtitle = v,
        "TITLETRANSLIT" => song.title_latin = v,
        "ARTIST" => song.artist = v,
        "ARTISTTRANSLIT" => song.artist_latin = v,
        "CREDIT" => song.credit = v,
        "MUSIC" | "FILE" => song.music = v,
        _ => {}
    }
}

fn sm(text: &str) -> (Song, Vec<Chart>) {
    let mut song = Song::default();
    let mut out: Vec<Chart> = vec![];
    // .ssc: a chart's tags follow its #NOTEDATA, and its own timing replaces the song's
    let mut ssc: Option<Chart> = None;
    for (name, value) in tags(text) {
        if name == "NOTEDATA" {
            out.extend(ssc.take().filter(|c| c.keys > 0));
            let timing = song.timing.clone();
            ssc = Some(Chart { keys: 0, difficulty: "Edit", description: String::new(), credit: String::new(), meter: 0, body: Body::Rows(String::new()), timing });
            continue;
        }
        let timing = match &mut ssc {
            Some(c) => &mut c.timing,
            None => &mut song.timing,
        };
        match name.as_str() {
            "OFFSET" => timing.offset = value.parse().unwrap_or(0.0),
            "BPMS" => timing.bpms = pairs(&value),
            "STOPS" | "FREEZES" => timing.stops = pairs(&value),
            "DELAYS" => timing.delays = pairs(&value),
            "WARPS" => timing.warps = pairs(&value),
            "FAKES" => timing.fakes = pairs(&value),
            _ => match &mut ssc {
                Some(c) => match name.as_str() {
                    "DIFFICULTY" => c.difficulty = difficulty(&value),
                    "METER" => c.meter = value.parse().unwrap_or(0),
                    "DESCRIPTION" | "CHARTNAME" if c.description.is_empty() => c.description = value,
                    "CREDIT" => c.credit = value,
                    "NOTES" | "NOTES2" => {
                        c.keys = width(&value);
                        c.body = Body::Rows(value);
                    }
                    _ => {}
                },
                // .sm: type:description:difficulty:meter:radar:notes, with the song's timing
                None if name == "NOTES" || name == "NOTES2" => {
                    let f: Vec<&str> = value.splitn(6, ':').collect();
                    if let [_, description, diff, meter, _, notes] = f[..] {
                        out.push(Chart {
                            keys: width(notes),
                            difficulty: difficulty(diff),
                            description: description.trim().to_string(),
                            credit: String::new(),
                            meter: meter.trim().parse().unwrap_or(0),
                            body: Body::Rows(notes.to_string()),
                            timing: Timing::default(),
                        });
                    }
                }
                None => song_tag(&mut song, &name, &value),
            },
        }
    }
    out.extend(ssc.take().filter(|c| c.keys > 0));
    // .sm charts all keep the song's timing, which can come after them
    for c in &mut out {
        if c.timing.bpms.is_empty() {
            c.timing = song.timing.clone();
        }
        c.timing = settled(std::mem::take(&mut c.timing));
    }
    (song, out)
}

fn dwi(text: &str) -> (Song, Vec<Chart>) {
    let mut song = Song::default();
    let mut charts = vec![];
    for (name, value) in tags(text) {
        let t = &mut song.timing;
        match name.as_str() {
            "BPM" => {
                if let Some(b) = value.parse::<f64>().ok().filter(|b| *b > 0.0) {
                    t.bpms.insert(0, (0.0, b));
                }
            }
            // milliseconds before beat 0, read as a whole number
            "GAP" => t.offset = -(int(&value) as f64) / 1000.0,
            // at quarter beats, in milliseconds
            "FREEZE" => t.stops.extend(pairs(&value).into_iter().map(|(b, ms)| (b / 4.0, ms / 1000.0))),
            "CHANGEBPM" | "BPMCHANGE" => t.bpms.extend(pairs(&value).into_iter().filter(|p| p.1 > 0.0).map(|(b, bpm)| (b / 4.0, bpm))),
            "SINGLE" | "DOUBLE" | "SOLO" => {
                let f: Vec<&str> = value.split(':').map(str::trim).collect();
                if f.len() < 3 {
                    continue;
                }
                let keys = match name.as_str() {
                    "SINGLE" => 4,
                    "DOUBLE" => 8,
                    _ => 6,
                };
                let meter = if f[1].is_empty() { 1 } else { int(f[1]) };
                let body = Body::Dwi(f[2].to_string(), f.get(3).unwrap_or(&"").to_string());
                charts.push(Chart { keys, difficulty: difficulty(f[0]), description: String::new(), credit: String::new(), meter, body, timing: Timing::default() });
            }
            _ => song_tag(&mut song, &name, &value),
        }
    }
    for c in &mut charts {
        c.timing = settled(song.timing.clone());
    }
    (song, charts)
}

// as C's atoi: the whole number a string starts with
fn int(v: &str) -> i64 {
    let v = v.trim();
    let end = v.char_indices().find(|&(i, c)| !(c.is_ascii_digit() || (i == 0 && (c == '-' || c == '+')))).map_or(v.len(), |(i, _)| i);
    v[..end].parse().unwrap_or(0)
}

// "beat=value,beat=value", a warp's or fake's value being its length in beats
fn pairs(v: &str) -> Vec<(f64, f64)> {
    let mut out: Vec<(f64, f64)> = v
        .split(',')
        .filter_map(|p| {
            let mut it = p.split('=');
            Some((it.next()?.trim().parse().ok()?, it.next()?.trim().parse().ok()?))
        })
        .collect();
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out
}

// as Etterna reads difficulty names, old ones included
fn difficulty(v: &str) -> &'static str {
    match v.trim().to_ascii_lowercase().as_str() {
        "beginner" => "Beginner",
        "easy" | "basic" | "light" => "Easy",
        "medium" | "another" | "trick" | "standard" | "difficult" => "Medium",
        "hard" | "ssr" | "maniac" | "heavy" => "Hard",
        "challenge" | "smaniac" | "expert" | "oni" => "Challenge",
        _ => "Edit",
    }
}

fn rows(notes: &str) -> impl Iterator<Item = &str> {
    notes.lines().map(str::trim).filter(|l| !l.is_empty() && !l.contains(','))
}

fn width(notes: &str) -> usize {
    rows(notes).next().map_or(0, |r| r.chars().count())
}

// Etterna keeps 48 rows to a beat, and every note on one of them
fn row(beat: f64) -> f64 {
    (beat * 48.0).round() / 48.0
}

const FAST_BPM: f64 = 9_999_999.0;

// Old files skip parts of a song with negative BPMs and stops, or huge BPMs, which Etterna turns
// into warps as it loads them, as here (SMLoader::ProcessBPMsAndStops). Stops before beat 0 move
// the offset, BPMs before it are dropped, and BPMs and stops of 0 are ignored
fn settled(mut t: Timing) -> Timing {
    t.bpms.retain(|p| p.1 != 0.0);
    t.stops.retain(|p| p.1 != 0.0);
    t.bpms.sort_by(|a, b| a.0.total_cmp(&b.0));
    t.stops.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (bpms, stops) = (std::mem::take(&mut t.bpms), std::mem::take(&mut t.stops));
    let (mut bi, mut si) = (0, 0);
    while si < stops.len() && stops[si].0 < 0.0 {
        t.offset -= stops[si].1;
        si += 1;
    }
    let mut bpm = 0.0;
    while bi < bpms.len() && bpms[bi].0 <= 0.0 {
        bpm = bpms[bi].1;
        bi += 1;
    }
    if bpm == 0.0 {
        match bpms.get(bi) {
            Some(p) => {
                bpm = p.1;
                bi += 1;
            }
            None => bpm = 60.0,
        }
    }
    let warping = |b: f64| b < 0.0 || b > FAST_BPM;
    let mut out_bpms = vec![];
    if bpm > 0.0 && bpm <= FAST_BPM {
        out_bpms.push((0.0, bpm));
    }
    let (mut prev, mut start, mut before, mut ofs) = (0.0, -1.0, 0.0, 0.0);
    while bi < bpms.len() || si < stops.len() {
        let is_bpm = si == stops.len() || (bi < bpms.len() && bpms[bi].0 <= stops[si].0);
        let (at, v) = if is_bpm { bpms[bi] } else { stops[si] };
        if bpm <= FAST_BPM {
            ofs += (at - prev) * 60.0 / bpm;
            if start >= 0.0 && bpm > 0.0 && ofs > 0.0 {
                t.warps.push((start, at - ofs * bpm / 60.0 - start));
                if bpm != before {
                    out_bpms.push((start, bpm));
                }
                start = -1.0;
            }
        }
        prev = at;
        if is_bpm {
            if start < 0.0 && warping(v) {
                (start, before, ofs) = (at, bpm, 0.0);
            } else if start < 0.0 {
                out_bpms.push((at, v));
            }
            bpm = v;
            bi += 1;
        } else {
            if start < 0.0 && v < 0.0 {
                (start, before, ofs) = (at, bpm, v);
            } else if start < 0.0 {
                t.stops.push((at, v));
            } else {
                ofs += v;
                if v > 0.0 && ofs > 0.0 {
                    t.warps.push((start, at - start));
                    t.stops.push((at, ofs));
                    if warping(bpm) {
                        (start, ofs) = (at, 0.0);
                    } else {
                        if bpm != before {
                            out_bpms.push((start, bpm));
                        }
                        start = -1.0;
                    }
                }
            }
            si += 1;
        }
    }
    if start >= 0.0 {
        let end = if warping(bpm) { 99_999_999.0 } else { prev - ofs * bpm / 60.0 };
        t.warps.push((start, end - start));
        if bpm != before {
            out_bpms.push((start, bpm));
        }
    }
    // a later one at the same beat takes its place, as in Etterna
    out_bpms.sort_by(|a, b| a.0.total_cmp(&b.0));
    for p in out_bpms {
        match t.bpms.last_mut() {
            Some(last) if last.0 == p.0 => *last = p,
            _ => t.bpms.push(p),
        }
    }
    t.warps.sort_by(|a, b| a.0.total_cmp(&b.0));
    // Etterna keeps every change on a row
    for list in [&mut t.bpms, &mut t.stops, &mut t.delays, &mut t.warps, &mut t.fakes] {
        for p in list.iter_mut() {
            p.0 = row(p.0);
        }
    }
    t
}

impl Timing {
    fn bpm_at(&self, beat: f64) -> f64 {
        self.bpms.iter().rev().find(|(at, _)| *at <= beat).or(self.bpms.first()).map_or(60.0, |p| p.1)
    }

    // seconds from the song's start to a beat: its tempo up to there, without the beats warped
    // over, plus the stops before it and the delays at or before it
    fn time(&self, beat: f64) -> f64 {
        let mut cuts: Vec<f64> = vec![0.0, beat];
        cuts.extend(self.bpms.iter().map(|p| p.0));
        for (at, len) in &self.warps {
            cuts.extend([*at, at + len]);
        }
        cuts.retain(|c| (0.0..=beat).contains(c));
        cuts.sort_by(f64::total_cmp);
        cuts.dedup();
        let mut t = -self.offset;
        for w in cuts.windows(2) {
            let (a, b) = (w[0], w[1]);
            let warped = self.warps.iter().any(|(at, len)| a >= *at && b <= at + len);
            if !warped {
                t += (b - a) * 60.0 / self.bpm_at(a);
            }
        }
        t += self.stops.iter().filter(|(at, _)| *at < beat).map(|p| p.1).sum::<f64>();
        t += self.delays.iter().filter(|(at, _)| *at <= beat).map(|p| p.1).sum::<f64>();
        t
    }

    // time() for many beats: the tempo map worked out once
    fn clock(&self) -> Clock {
        let mut points: Vec<f64> = vec![0.0];
        points.extend(self.bpms.iter().map(|p| p.0));
        for (at, len) in &self.warps {
            points.extend([*at, at + len]);
        }
        points.retain(|c| *c >= 0.0);
        points.sort_by(f64::total_cmp);
        points.dedup();
        let mut spans = vec![];
        let mut sum = 0.0;
        for (i, &a) in points.iter().enumerate() {
            let next = points.get(i + 1).copied();
            let warped = next.is_some_and(|b| self.warps.iter().any(|(at, len)| a >= *at && b <= at + len));
            let per_beat = if warped { 0.0 } else { 60.0 / self.bpm_at(a) };
            spans.push((a, sum, per_beat));
            if let Some(b) = next {
                sum += (b - a) * per_beat;
            }
        }
        let summed = |l: &[(f64, f64)]| {
            let mut l = l.to_vec();
            l.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut total = 0.0;
            l.into_iter().map(|(at, v)| {
                total += v;
                (at, total)
            }).collect()
        };
        Clock { offset: self.offset, spans, stops: summed(&self.stops), delays: summed(&self.delays) }
    }

    fn judged(&self, beat: f64) -> bool {
        let inside = |l: &[(f64, f64)]| l.iter().any(|(at, len)| beat >= *at && beat < at + len);
        !inside(&self.warps) && !inside(&self.fakes)
    }
}

struct Clock {
    offset: f64,
    // (beat, seconds from beat 0 to it, seconds a beat from it)
    spans: Vec<(f64, f64, f64)>,
    // (beat, the total to and with it)
    stops: Vec<(f64, f64)>,
    delays: Vec<(f64, f64)>,
}

impl Clock {
    fn time(&self, beat: f64) -> f64 {
        let mut t = -self.offset;
        if beat >= 0.0 {
            let i = self.spans.partition_point(|s| s.0 <= beat).saturating_sub(1);
            let (at, sum, per_beat) = self.spans[i];
            t += sum + (beat - at) * per_beat;
        }
        let total = |l: &[(f64, f64)], n: usize| if n == 0 { 0.0 } else { l[n - 1].1 };
        t += total(&self.stops, self.stops.partition_point(|s| s.0 < beat));
        t += total(&self.delays, self.delays.partition_point(|s| s.0 <= beat));
        t
    }
}

// (column, ms) of each mine Etterna judges
fn mines(chart: &Chart) -> Vec<(usize, f64)> {
    let Body::Rows(text) = &chart.body else { return vec![] };
    let t = &chart.timing;
    let mut out = vec![];
    for (m, measure) in text.split(',').enumerate() {
        let lines: Vec<&str> = rows(measure).collect();
        let n = lines.len().max(1) as f64;
        for (i, line) in lines.iter().enumerate() {
            let beat = row(4.0 * m as f64 + 4.0 * i as f64 / n);
            for (col, c) in line.chars().take(chart.keys).enumerate() {
                if c == 'M' && t.judged(beat) {
                    out.push((col, t.time(beat) * 1000.0));
                }
            }
        }
    }
    out.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
    out
}

fn rows_notes(text: &str, keys: usize) -> Vec<Note> {
    let mut out = vec![];
    let mut held: Vec<Option<f64>> = vec![None; keys];
    for (m, measure) in text.split(',').enumerate() {
        let lines: Vec<&str> = rows(measure).collect();
        let n = lines.len().max(1) as f64;
        for (i, line) in lines.iter().enumerate() {
            let beat = row(4.0 * m as f64 + 4.0 * i as f64 / n);
            for (col, c) in line.chars().take(keys).enumerate() {
                match c {
                    '1' | 'L' => out.push((col, beat, None)),
                    '2' | '4' => {
                        // a hold that never ended is a tap
                        if let Some(start) = held[col].replace(beat) {
                            out.push((col, start, None));
                        }
                    }
                    '3' => {
                        if let Some(start) = held[col].take() {
                            out.push((col, start, Some(beat)));
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    out.extend(held.iter().enumerate().filter_map(|(col, h)| h.map(|start| (col, start, None))));
    out
}

#[derive(Clone, Copy, PartialEq)]
enum Arrow {
    Left,
    UpLeft,
    Down,
    Up,
    UpRight,
    Right,
}

// a DWI character's arrows, laid out as a numpad
fn dwi_arrows(c: char) -> &'static [Arrow] {
    use Arrow::*;
    match c {
        '1' => &[Down, Left],
        '2' => &[Down],
        '3' => &[Down, Right],
        '4' => &[Left],
        '6' => &[Right],
        '7' => &[Up, Left],
        '8' => &[Up],
        '9' => &[Up, Right],
        'A' => &[Up, Down],
        'B' => &[Left, Right],
        'C' => &[UpLeft],
        'D' => &[UpRight],
        'E' => &[Left, UpLeft],
        'F' => &[UpLeft, Down],
        'G' => &[UpLeft, Up],
        'H' => &[UpLeft, Right],
        'I' => &[Left, UpRight],
        'J' => &[Down, UpRight],
        'K' => &[Up, UpRight],
        'L' => &[UpRight, Right],
        'M' => &[UpLeft, UpRight],
        _ => &[],
    }
}

fn dwi_column(keys: usize, pad: usize, a: Arrow) -> usize {
    use Arrow::*;
    if keys == 6 {
        return [Left, UpLeft, Down, Up, UpRight, Right].iter().position(|x| *x == a).unwrap_or(0);
    }
    // Etterna puts the diagonals, which 4 and 8 keys don't have, on the first column
    [Left, Down, Up, Right].iter().position(|x| *x == a).map_or(0, |c| c + 4 * pad)
}

fn dwi_put(grid: &mut Grid, keys: usize, pad: usize, c: char, at: i64, head: bool) {
    for a in dwi_arrows(c) {
        grid[dwi_column(keys, pad, *a).min(keys - 1)].insert(at, head);
    }
}

// as Etterna's DWI loader: eighths unless brackets say otherwise, <> for notes together, "4!4" a
// hold, which ends at the next note in its column
fn dwi_notes(steps: [&str; 2], keys: usize) -> Vec<Note> {
    // per column: row, and whether a hold starts there
    let mut grid: Grid = vec![Default::default(); keys];
    for (pad, steps) in steps.iter().enumerate() {
        let d: Vec<char> = steps.chars().filter(|c| !c.is_whitespace()).collect();
        let (mut beat, mut step) = (0.0f64, 0.5f64);
        let mut i = 0;
        while i < d.len() {
            let c = d[i];
            i += 1;
            match c {
                '(' => step = 0.25,
                '[' => step = 1.0 / 6.0,
                '{' => step = 1.0 / 16.0,
                '`' => step = 1.0 / 48.0,
                ')' | ']' | '}' | '\'' | '>' => step = 0.5,
                '!' => {}
                _ => {
                    let mut together = false;
                    if c == '<' {
                        // once a 192nd marker, now notes together: a 0 before the > says which
                        if d[i..].iter().take_while(|c| **c != '>').any(|c| *c == '0') {
                            step = 1.0 / 48.0;
                            continue;
                        }
                        together = true;
                        i += 1;
                    }
                    let at = (beat * 48.0).round() as i64;
                    i -= 1;
                    while i < d.len() {
                        let c = d[i];
                        i += 1;
                        if together && c == '>' {
                            break;
                        }
                        dwi_put(&mut grid, keys, pad, c, at, false);
                        if i + 1 < d.len() && d[i] == '!' {
                            dwi_put(&mut grid, keys, pad, d[i + 1], at, true);
                            i += 2;
                        }
                        if !together {
                            break;
                        }
                    }
                    beat += step;
                }
            }
        }
    }
    let mut out = vec![];
    for (col, rows) in grid.iter().enumerate() {
        let rows: Vec<(i64, bool)> = rows.iter().map(|(r, h)| (*r, *h)).collect();
        let mut i = 0;
        while i < rows.len() {
            let (at, head) = rows[i];
            let beat = at as f64 / 48.0;
            if !head {
                out.push((col, beat, None));
            } else if let Some((end, _)) = rows.get(i + 1) {
                // the next note in the column is where it's let go, and not a note of its own
                out.push((col, beat, Some(*end as f64 / 48.0)));
                i += 1;
            }
            i += 1;
        }
    }
    out
}

// the chart as Etterna hands it to MinaCalc (NoteData::SerializeNoteData2): a row for each beat
// with a tap or hold head, as the columns on it and its time in seconds, counted from the first
// row with anything on it, mines and lifts too. Exact times, as rounding them to the whole ms of a
// .osu moves the MSD by tenths
pub(crate) fn calc_rows(text: &str, extension: &str, want: &Wanted) -> Option<(Vec<u32>, Vec<f32>)> {
    let (_, chart) = picked(text, extension, want)?;
    let t = &chart.timing;
    // row -> columns tapped on it
    let mut found = std::collections::BTreeMap::<i64, u32>::new();
    let at = |beat: f64| (beat * 48.0).round() as i64;
    match &chart.body {
        Body::Rows(text) => {
            for (m, measure) in text.split(',').enumerate() {
                let lines: Vec<&str> = rows(measure).collect();
                let n = lines.len().max(1) as f64;
                for (i, line) in lines.iter().enumerate() {
                    let beat = row(4.0 * m as f64 + 4.0 * i as f64 / n);
                    if !t.judged(beat) {
                        continue;
                    }
                    for (col, c) in line.chars().take(chart.keys).enumerate() {
                        match c {
                            '1' | '2' | '4' => *found.entry(at(beat)).or_default() |= 1 << col,
                            'M' | 'L' | 'F' | 'K' => _ = found.entry(at(beat)).or_default(),
                            _ => {}
                        }
                    }
                }
            }
        }
        Body::Dwi(a, b) => {
            for (col, beat, _) in dwi_notes([a, b], chart.keys) {
                if t.judged(beat) {
                    *found.entry(at(beat)).or_default() |= 1 << col;
                }
            }
        }
    }
    let clock = t.clock();
    let first = clock.time(*found.keys().next()? as f64 / 48.0);
    let (masks, times) = found.into_iter().filter(|r| r.1 != 0).map(|(r, mask)| (mask, (clock.time(r as f64 / 48.0) - first) as f32)).unzip();
    Some((masks, times))
}

// (column, start ms, end ms for a hold), without the notes Etterna doesn't judge
fn timed(chart: &Chart) -> Vec<(usize, i64, Option<i64>)> {
    let notes = match &chart.body {
        Body::Rows(text) => rows_notes(text, chart.keys),
        Body::Dwi(a, b) => dwi_notes([a, b], chart.keys),
    };
    let t = &chart.timing;
    let ms = |beat: f64| (t.time(beat) * 1000.0).round() as i64;
    let mut out: Vec<_> = notes.into_iter().filter(|n| t.judged(n.1)).map(|(col, start, end)| (col, ms(start), end.map(ms))).collect();
    out.sort_by_key(|n| (n.1, n.0));
    out
}

// osu! has no stops or warps: the notes are where they are anyway, and a red line after each
// pause starts the beat again where the song goes on
fn timing_points(t: &Timing) -> Vec<(i64, f64)> {
    let mut at: Vec<f64> = vec![0.0];
    at.extend(t.bpms.iter().map(|p| p.0));
    at.extend(t.stops.iter().chain(&t.delays).map(|p| p.0));
    at.extend(t.warps.iter().map(|w| w.0 + w.1).filter(|b| *b < 1_000_000.0));
    at.retain(|b| *b >= 0.0);
    at.sort_by(f64::total_cmp);
    at.dedup();
    let mut out: Vec<(i64, f64)> = vec![];
    for b in at {
        let stopped: f64 = t.stops.iter().filter(|s| s.0 == b).map(|s| s.1).sum();
        let ms = ((t.time(b) + stopped) * 1000.0).round() as i64;
        let point = (ms, 60_000.0 / t.bpm_at(b));
        match out.last_mut() {
            Some(last) if last.0 == ms => *last = point,
            _ => out.push(point),
        }
    }
    out
}

fn osu(song: &Song, chart: &Chart, notes: &[(usize, i64, Option<i64>)], mines: &[(usize, f64)]) -> String {
    let clean = |s: &str| s.replace(['\r', '\n'], " ").trim().to_string();
    let full = if song.subtitle.is_empty() { song.title.clone() } else { format!("{} {}", song.title, song.subtitle) };
    let title = if song.title_latin.is_empty() { &full } else { &song.title_latin };
    let artist = if song.artist_latin.is_empty() { &song.artist } else { &song.artist_latin };
    let creator = if chart.credit.is_empty() { &song.credit } else { &chart.credit };
    let version = if chart.difficulty == "Edit" && !chart.description.is_empty() { chart.description.as_str() } else { chart.difficulty };
    let mut out = String::from("osu file format v14\n\n[General]\n");
    out += &format!("AudioFilename: {}\nAudioLeadIn: 0\nMode: 3\n\n", clean(&song.music));
    out += &format!(
        "[Metadata]\nTitle:{}\nTitleUnicode:{}\nArtist:{}\nArtistUnicode:{}\nCreator:{}\nVersion:{}\nTags:etterna\n\n",
        clean(title),
        clean(&full),
        clean(artist),
        clean(&song.artist),
        clean(creator),
        clean(version)
    );
    out += &format!("[Difficulty]\nHPDrainRate:8\nCircleSize:{}\nOverallDifficulty:8\nApproachRate:5\nSliderMultiplier:1.4\nSliderTickRate:1\n\n[TimingPoints]\n", chart.keys);
    for (ms, beat_length) in timing_points(&chart.timing) {
        out += &format!("{ms},{beat_length},4,1,0,100,1,0\n");
    }
    out += "\n[HitObjects]\n";
    for (col, start, end) in notes {
        let x = ((*col as f64 + 0.5) * 512.0 / chart.keys as f64).floor() as i64;
        out += &match end {
            Some(end) => format!("{x},192,{start},128,0,{end}:0:0:0:0:\n"),
            None => format!("{x},192,{start},1,0,0:0:0:0:\n"),
        };
    }
    // osu! skips a section it doesn't know; Mania Tracker judges the mines from it, so it's there even empty
    out += "\n[EtternaMines]\n";
    for (col, ms) in mines {
        // + 0.0 turns -0 into 0
        out += &format!("{},{col}\n", (ms * 1000.0).round() / 1000.0 + 0.0);
    }
    out
}

// a chart made here from an Etterna chart, as an .ssc of its own: the chart's own timing with the song
// moved `shift_ms` later, and `notes` (column, ms, hold end ms, in the chart's time) on the chart's rows
pub(crate) struct Made<'a> {
    pub notes: &'a [(usize, f64, Option<f64>)],
    pub shift_ms: f64,
    pub version: &'a str,
    pub music: &'a str,
    pub background: Option<&'a str>,
}

pub(crate) fn to_ssc(text: &str, extension: &str, want: &Wanted, made: &Made) -> Result<String, String> {
    let (song, chart) = picked(text, extension, want).ok_or("Couldn't read the chart.")?;
    let steps = match chart.keys {
        3 => "dance-threepanel",
        4 => "dance-single",
        5 => "pump-single",
        6 => "dance-solo",
        7 => "kb7-single",
        8 => "dance-double",
        9 => "pnm-nine",
        10 => "pump-double",
        k => return Err(format!("Etterna has no {k}K.")),
    };
    let t = &chart.timing;
    let clock = t.clock();
    let at = |r: i64| clock.time(r as f64 / 48.0) * 1000.0;
    // the row whose time is nearest, the last of several at one time: rows warped over share the
    // time of the row the warp ends on
    let row_of = |ms: f64| -> i64 {
        let mut hi = 48;
        while at(hi) < ms && hi < 1 << 28 {
            hi *= 2;
        }
        let mut lo = 0;
        while lo < hi {
            let mid = (lo + hi) / 2;
            if at(mid) < ms {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        let r = if lo > 0 && (ms - at(lo - 1)).abs() <= (at(lo) - ms).abs() { lo - 1 } else { lo };
        let same = at(r);
        if at(r + 1) != same {
            return r;
        }
        // the first row after at a later time, found as above
        let mut step = 2;
        while at(r + step) == same && step < 1 << 28 {
            step *= 2;
        }
        let (mut lo, mut hi) = (r + step / 2, r + step);
        while lo < hi {
            let mid = (lo + hi) / 2;
            if at(mid) == same {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        lo - 1
    };
    let keys = chart.keys;
    let mut rows: std::collections::BTreeMap<i64, Vec<u8>> = std::collections::BTreeMap::new();
    let put = |r: i64, col: usize, c: u8, rows: &mut std::collections::BTreeMap<i64, Vec<u8>>| {
        let line = rows.entry(r).or_insert_with(|| vec![b'0'; keys]);
        if line[col] == b'0' || c != b'3' {
            line[col] = c;
            true
        } else {
            false
        }
    };
    let notes: Vec<(usize, i64, Option<i64>)> = made.notes.iter().filter(|n| n.0 < keys).map(|&(col, start, end)| {
        let head = row_of(start);
        (col, head, end.map(row_of).filter(|e| *e > head))
    }).collect();
    for &(col, head, end) in &notes {
        put(head, col, if end.is_some() { b'2' } else { b'1' }, &mut rows);
    }
    // tails after every head, so a head on a tail's row keeps its place and the tail goes a row earlier
    for &(col, head, end) in &notes {
        if let Some(tail) = end {
            if !put(tail, col, b'3', &mut rows) && tail - 1 > head {
                put(tail - 1, col, b'3', &mut rows);
            }
        }
    }
    // the chart's mines over the part kept: from the first note to the last note's end
    let kept = |r: i64| notes.iter().map(|n| n.1).min().is_some_and(|a| r >= a) && notes.iter().map(|n| n.2.unwrap_or(n.1)).max().is_some_and(|b| r <= b);
    for (col, ms) in mines(&chart) {
        let r = row_of(ms);
        let held = notes.iter().any(|&(c, head, end)| c == col && end.is_some_and(|e| r >= head && r <= e));
        if col < keys && kept(r) && !held {
            let line = rows.entry(r).or_insert_with(|| vec![b'0'; keys]);
            if line[col] == b'0' {
                line[col] = b'M';
            }
        }
    }
    let last = rows.keys().next_back().copied().ok_or("There are no notes.")?;
    if last / 192 > 50_000 {
        return Err("This chart is too long to write out.".into());
    }
    let mut data = String::new();
    for m in 0..=last / 192 {
        if m > 0 {
            data += ",\n";
        }
        let here: Vec<(i64, &Vec<u8>)> = rows.range(m * 192..(m + 1) * 192).map(|(r, l)| (r - m * 192, l)).collect();
        let lines = [4, 8, 12, 16, 24, 32, 48, 64, 96, 192].into_iter().find(|d| here.iter().all(|(r, _)| r % (192 / d) == 0)).unwrap_or(192);
        let step = 192 / lines;
        for i in 0..lines {
            match here.iter().find(|(r, _)| *r == i * step) {
                Some((_, l)) => data += &String::from_utf8_lossy(l),
                None => data += &"0".repeat(keys),
            }
            data.push('\n');
        }
    }
    let clean = |s: &str| s.replace([';', ':', '#', '\r', '\n', '\\'], " ").trim().to_string();
    let number = |x: f64| format!("{x:.6}");
    let list = |l: &[(f64, f64)]| l.iter().map(|(a, b)| format!("{}={}", number(*a), number(*b))).collect::<Vec<_>>().join(",\n");
    let credit = if chart.credit.is_empty() { &song.credit } else { &chart.credit };
    let mut out = String::from("#VERSION:0.83;\n");
    out += &format!("#TITLE:{};\n#SUBTITLE:{};\n#ARTIST:{};\n", clean(&song.title), clean(&song.subtitle), clean(&song.artist));
    out += &format!("#TITLETRANSLIT:{};\n#ARTISTTRANSLIT:{};\n#CREDIT:{};\n", clean(&song.title_latin), clean(&song.artist_latin), clean(credit));
    out += &format!("#MUSIC:{};\n#BACKGROUND:{};\n", clean(made.music), made.background.map(clean).unwrap_or_default());
    out += &format!("#OFFSET:{};\n#SAMPLESTART:0;\n#SAMPLELENGTH:15;\n#SELECTABLE:YES;\n", number(t.offset - made.shift_ms / 1000.0));
    out += &format!("#BPMS:{};\n#STOPS:{};\n#DELAYS:{};\n#WARPS:{};\n", list(&t.bpms), list(&t.stops), list(&t.delays), list(&t.warps));
    out += &format!("\n#NOTEDATA:;\n#STEPSTYPE:{steps};\n#DESCRIPTION:{};\n#DIFFICULTY:Edit;\n#METER:{};\n#CREDIT:{};\n#NOTES:\n{data};\n", clean(made.version), chart.meter.max(1), clean(credit));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SM: &str = "#TITLE:t;\n#OFFSET:-0.5;\n#BPMS:0.000=120.000,4.000=240.000;\n#STOPS:2.000=1.000;\n#NOTES:\n     dance-single:\n     :\n     Challenge:\n     12:\n     0,0,0,0,0:\n1000\n0100\n0010\n0001\n,\n2000\n0000\n3000\n0000\n;\n";

    fn ms(text: &str, ext: &str, i: usize) -> Vec<(usize, i64, Option<i64>)> {
        let (_, charts) = if ext == "dwi" { dwi(text) } else { sm(text) };
        timed(&charts[i])
    }

    fn times(o: &str) -> Vec<(usize, i64, i64)> {
        let mut n = crate::beatmap::parse_chart(o).unwrap().notes.iter().map(|n| (n.column, n.time as i64, n.end_time as i64)).collect::<Vec<_>>();
        n.sort_by_key(|x| (x.1, x.0));
        n
    }

    // a chart's notes written out again on its own timing, the song a second later: every note a second later
    fn again(text: &str, ext: &str, want: &Wanted, shift: f64) -> Option<(String, String)> {
        let osu = to_osu(text, ext, want)?;
        let notes: Vec<(usize, f64, Option<f64>)> = times(&osu).iter().map(|n| (n.0, n.1 as f64, (n.2 != n.1).then_some(n.2 as f64))).collect();
        let ssc = to_ssc(text, ext, want, &Made { notes: &notes, shift_ms: shift, version: "v", music: "a.ogg", background: None }).ok()?;
        let back = to_osu(&ssc, "ssc", &Wanted { keys: want.keys, difficulty: "Edit", meter: want.meter.max(1) })?;
        Some((osu, back))
    }

    fn off_by(osu: &str, back: &str, shift: i64) -> i64 {
        let (a, b) = (times(osu), times(back));
        if a.len() != b.len() {
            return i64::MAX;
        }
        a.iter().zip(&b).map(|(x, y)| if x.0 != y.0 { i64::MAX } else { (x.1 + shift - y.1).abs().max((x.2 + shift - y.2).abs()) }).max().unwrap_or(0)
    }

    #[test]
    fn mines_go_in_a_section_of_their_own() {
        let text = "#OFFSET:0;\n#BPMS:0=120;\n#NOTES:dance-single::Hard:9::\n1000\nM000\n0M10\n0000\n;\n";
        let osu = to_osu(text, "sm", &Wanted { keys: 4, difficulty: "Hard", meter: 9 }).unwrap();
        assert!(osu.ends_with("[HitObjects]\n64,192,0,1,0,0:0:0:0:\n320,192,1000,1,0,0:0:0:0:\n\n[EtternaMines]\n500,0\n1000,1\n"), "{osu}");
        assert_eq!(crate::beatmap::parse_chart(&osu).unwrap().notes.len(), 2);
        let none = to_osu(SM, "sm", &Wanted { keys: 4, difficulty: "Challenge", meter: 12 }).unwrap();
        assert!(none.ends_with("\n[EtternaMines]\n"));
    }

    #[test]
    fn a_chart_made_here_keeps_its_mines() {
        let text = "#OFFSET:0;\n#BPMS:0=120;\n#NOTES:dance-single::Hard:9::\nM000\n1M00\n2000\nMM00\n3000\nMM10\n0000\nM000\n;\n";
        let want = Wanted { keys: 4, difficulty: "Hard", meter: 9 };
        let notes = [(0, 250.0, None), (0, 500.0, Some(1000.0)), (2, 1250.0, None)];
        let ssc = to_ssc(text, "sm", &want, &Made { notes: &notes, shift_ms: 0.0, version: "v", music: "a.ogg", background: None }).unwrap();
        let back = to_osu(&ssc, "ssc", &Wanted { keys: 4, difficulty: "Edit", meter: 9 }).unwrap();
        // the one before the first note and the one after the last are cut off, the one under the hold dropped
        assert!(back.ends_with("[EtternaMines]\n250,1\n750,1\n1250,0\n1250,1\n"), "{back}");
    }

    // the notes Etterna loads, unmodified, give the same .osu as the file; mirrored, the columns flip
    #[test]
    fn a_chart_as_played() {
        let text = "#OFFSET:0;\n#BPMS:0=120;\n#NOTES:dance-single::Hard:9::\n1M00\n2000\n0010\n3M00\n;\n";
        let want = Wanted { keys: 4, difficulty: "Hard", meter: 9 };
        let mut tracks = vec![vec![(0, 1, 0), (48, 2, 96)], vec![(0, 4, 0), (144, 4, 0)], vec![(96, 1, 0)], vec![]];
        assert_eq!(played_osu(text, "sm", &want, &tracks), to_osu(text, "sm", &want));
        tracks.reverse();
        let mirrored = played_osu(text, "sm", &want, &tracks).unwrap();
        assert!(mirrored.contains("448,192,500,128,0,1500:0:0:0:0:\n") && mirrored.ends_with("[EtternaMines]\n0,2\n1500,2\n"), "{mirrored}");
        let clock = row_clock(text, "sm", &want).unwrap();
        assert_eq!((clock.ms(48), clock.ms(144)), (500.0, 1500.0));
    }

    #[test]
    fn the_clock_is_time() {
        let text = "#OFFSET:-0.2;\n#BPMS:0=120,4=-120,5=120,7.5=200,9=99999999,9.25=150;\n#STOPS:2=1,3=-0.5,8=0.25;\n#NOTES:dance-single::Hard:9::1000\n;\n";
        let (_, cs) = sm(text);
        let mut t = cs[0].timing.clone();
        t.delays = vec![(6.0, 0.3)];
        let clock = t.clock();
        for i in -10..800 {
            let beat = i as f64 / 48.0;
            assert!((clock.time(beat) - t.time(beat)).abs() < 1e-9, "{beat}: {} {}", clock.time(beat), t.time(beat));
        }
    }

    #[test]
    fn a_chart_made_here_keeps_its_timing() {
        let want = Wanted { keys: 4, difficulty: "Challenge", meter: 12 };
        let (osu, back) = again(SM, "sm", &want, 1000.0).unwrap();
        assert_eq!(off_by(&osu, &back, 1000), 0, "{:?}\n{:?}", times(&osu), times(&back));
        let text = "#OFFSET:0;\n#BPMS:0=120,4=-120,5=120;\n#STOPS:;\n#NOTES:dance-single::Hard:9::1000\n0000\n0000\n0000\n,\n1000\n1000\n1000\n1000\n;\n";
        let (osu, back) = again(text, "sm", &Wanted { keys: 4, difficulty: "Hard", meter: 9 }, 0.0).unwrap();
        assert_eq!(off_by(&osu, &back, 0), 0, "{:?}\n{:?}", times(&osu), times(&back));
    }

    // every chart under HASHI_SONGS, written out again a second later: the same notes a second later
    #[test]
    #[ignore]
    fn songs_made_again() {
        let (mut charts, mut off) = (0, 0);
        let mut dirs = vec![std::path::PathBuf::from(std::env::var("HASHI_SONGS").unwrap())];
        while let Some(dir) = dirs.pop() {
            for e in std::fs::read_dir(&dir).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    dirs.push(p);
                    continue;
                }
                let ext = p.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
                if !["sm", "ssc"].contains(&ext.as_str()) {
                    continue;
                }
                let text = String::from_utf8_lossy(&std::fs::read(&p).unwrap()).into_owned();
                let (_, all) = sm(&text);
                for c in all.iter().filter(|c| c.keys == 4 || c.keys == 7) {
                    let want = Wanted { keys: c.keys, difficulty: c.difficulty, meter: c.meter };
                    let Some((osu, back)) = again(&text, &ext, &want, 1000.0) else { continue };
                    charts += 1;
                    let worst = off_by(&osu, &back, 1000);
                    if worst > 1 {
                        off += 1;
                        println!("{} [{}]: worst {worst} ms", p.display(), c.difficulty);
                    }
                }
            }
        }
        println!("{charts} charts, {off} off");
    }

    #[test]
    fn beats_become_times() {
        let (_, cs) = sm(SM);
        assert_eq!((cs[0].keys, cs[0].difficulty, cs[0].meter), (4, "Challenge", 12));
        let n = ms(SM, "sm", 0);
        // beat 0 at 0.5 s; beat 2 at 1.5 s, the stop on it after its note; beat 3 a second later
        // plus 0.5 s; beat 4 at 120 bpm after that; the hold from beat 4 to 6 at 240 bpm
        assert_eq!(n[..4].iter().map(|x| x.1).collect::<Vec<_>>(), [500, 1000, 1500, 3000]);
        assert_eq!(n[4], (0, 3500, Some(4000)));
        // the beat starts again after the stop, and at the tempo change
        assert_eq!(timing_points(&cs[0].timing), [(500, 500.0), (2500, 500.0), (3500, 250.0)]);
    }

    #[test]
    fn calc_rows_are_taps_on_exact_times() {
        // 180 bpm: a mine first, which times start from, a jump, a lift and a hold, a sixth of a
        // beat apart
        let text = "#OFFSET:0.1;\n#BPMS:0=180;\n#NOTES:dance-single::Hard:9::\n0M00\n1100\n0L00\n2000\n0000\n3000\n;\n";
        let (masks, times) = calc_rows(text, "sm", &Wanted { keys: 4, difficulty: "Hard", meter: 9 }).unwrap();
        assert_eq!(masks, [0b11, 0b1]);
        let beat = 60.0 / 180.0 * 4.0 / 6.0;
        assert_eq!(times, [beat as f32, (3.0 * beat) as f32]);
    }

    #[test]
    fn ssc_charts_keep_their_own_timing() {
        let ssc = "#OFFSET:0;\n#BPMS:0=60;\n#NOTEDATA:;\n#STEPSTYPE:dance-single;\n#DIFFICULTY:Hard;\n#METER:10;\n#BPMS:0=120;\n#WARPS:1=1;\n#NOTES:\n1000\n1000\n1000\n1000\n;\n#NOTEDATA:;\n#DIFFICULTY:Easy;\n#METER:3;\n#NOTES:\n0100\n;\n";
        // the note in the warp is gone, and the warp takes no time
        assert_eq!(ms(ssc, "ssc", 0).iter().map(|x| x.1).collect::<Vec<_>>(), [0, 500, 1000]);
        assert_eq!(ms(ssc, "ssc", 1)[0].1, 0);
        let osu = to_osu(ssc, "ssc", &Wanted { keys: 4, difficulty: "Easy", meter: 3 }).unwrap();
        assert!(osu.contains("CircleSize:4") && osu.contains("192,192,0,1,0"), "{osu}");
    }

    #[test]
    fn negative_bpms_and_stops_are_warps() {
        // 120 bpm, then -120 from beat 4 to 5 takes half a second back: beats 4 to 6 are skipped
        let text = "#OFFSET:0;\n#BPMS:0=120,4=-120,5=120;\n#STOPS:;\n#NOTES:dance-single::Hard:9::1000\n0000\n0000\n0000\n,\n1000\n1000\n1000\n1000\n;\n";
        let (_, cs) = sm(text);
        assert_eq!(cs[0].timing.warps, [(4.0, 2.0)]);
        assert_eq!(ms(text, "sm", 0).iter().map(|x| x.1).collect::<Vec<_>>(), [0, 2000, 2500]);
        // a negative stop does the same
        let (_, cs) = sm("#OFFSET:0;\n#BPMS:0=60;\n#STOPS:2=-1;\n#NOTES:dance-single::Hard:9::1000\n;\n");
        assert_eq!(cs[0].timing.warps, [(2.0, 1.0)]);
    }

    #[test]
    fn dwi_steps() {
        // 120 bpm, beat 0 0.1 s in; eighths, a jump, a hold on right let go by the next right,
        // then sixteenths
        let text = "#TITLE:t;\n#BPM:120;\n#GAP:100;\n#SINGLE:MANIAC:9:\n2<48>6!6006\n(8888);\n#DOUBLE:BASIC:3:4:6;\n";
        assert_eq!(ms(text, "dwi", 0), [(1, 100, None), (0, 350, None), (2, 350, None), (3, 600, Some(1350)), (2, 1600, None), (2, 1725, None), (2, 1850, None), (2, 1975, None)]);
        assert_eq!(ms(text, "dwi", 1), [(0, 100, None), (7, 100, None)]);
        let osu = to_osu(text, "dwi", &Wanted { keys: 8, difficulty: "Easy", meter: 3 }).unwrap();
        assert!(osu.contains("CircleSize:8"), "{osu}");
    }

    #[test]
    fn the_same_chart_is_the_same_osu() {
        let want = Wanted { keys: 4, difficulty: "Challenge", meter: 12 };
        assert_eq!(to_osu(SM, "sm", &want), to_osu(&SM.replace('\n', "\r\n"), "sm", &want));
    }

    // Etterna's own MSD for charts against Hashi's, from a list made out of Etterna's cache: file,
    // keys, difficulty, meter, overall MSD at HASHI_RATE (1x if unset), title
    #[test]
    #[ignore]
    fn msd_matches_etterna() {
        let list = std::fs::read_to_string(std::env::var("HASHI_MSD_LIST").unwrap()).unwrap();
        let n: usize = std::env::var("HASHI_N").ok().and_then(|v| v.parse().ok()).unwrap_or(150);
        let rate: f64 = std::env::var("HASHI_RATE").ok().and_then(|v| v.parse().ok()).unwrap_or(1.0);
        let mut diffs = vec![];
        let (mut missing, mut failed) = (0, 0);
        for line in list.lines().take(n) {
            let f: Vec<&str> = line.split('\t').collect();
            let Ok(bytes) = std::fs::read(f[0]) else { missing += 1; continue };
            let text = String::from_utf8_lossy(&bytes);
            let want = Wanted { keys: f[1].parse().unwrap(), difficulty: f[2], meter: f[3].parse().unwrap() };
            let theirs: f64 = f[4].parse().unwrap();
            let ext = f[0].rsplit('.').next().unwrap();
            let Some((masks, times)) = calc_rows(&text, ext, &want) else { failed += 1; println!("no chart: {}", f[0]); continue };
            let ours = crate::dan::etterna_msd(&masks, &times, want.keys, rate).map_or(0.0, |m| m[0]);
            diffs.push((ours - theirs, theirs, ours, f[5].to_string(), f[1].to_string(), f[2].to_string()));
        }
        diffs.sort_by(|a, b| b.0.abs().total_cmp(&a.0.abs()));
        let mean = diffs.iter().map(|d| d.0.abs()).sum::<f64>() / diffs.len().max(1) as f64;
        let close = diffs.iter().filter(|d| d.0.abs() < 0.1).count();
        println!("{} charts, {missing} missing, {failed} not converted; mean |diff| {mean:.3}, within 0.1: {close}", diffs.len());
        for d in diffs.iter().take(15) {
            println!("{:+.2}  etterna {:.2} hashi {:.2}  {}K {}  {}", d.0, d.1, d.2, d.4, d.5, d.3);
        }
    }
}
