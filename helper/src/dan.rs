use std::collections::VecDeque;
use std::sync::Arc;

use serde_json::{json, Value};

use crate::Bridge;

// a map's results for a rate, as song select goes back and forth over a few
const KEEP: usize = 48;

#[derive(Default)]
pub(crate) struct Dans {
    done: VecDeque<(String, Value)>,
}

// one at a time, the newest selection is the one waited on
static RUNNING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

struct Wanted {
    md5: String,
    rate: f64,
    od: Option<&'static str>,
    // Invert or Hold Off, which make another chart
    convert: Option<&'static str>,
}

fn wanted(b: &Bridge) -> Option<Wanted> {
    let s = b.st();
    let map = s.reader.map.as_ref()?;
    let has = |name: &str| map.get("mods").and_then(Value::as_array).is_some_and(|m| m.iter().any(|m| m == name));
    Some(Wanted {
        md5: map.get("md5")?.as_str()?.to_string(),
        rate: map.get("rate").and_then(Value::as_f64).unwrap_or(1.0),
        od: match map.get("od").and_then(Value::as_str) {
            Some("HR") => Some("HR"),
            Some("EZ") => Some("EZ"),
            _ => None,
        },
        convert: ["HO", "IN"].into_iter().find(|m| has(m)),
    })
}

// the selected map's dan and MSD at its rate. 409 when osu! has moved on from `md5`
pub(crate) async fn selected(b: &Arc<Bridge>, md5: &str) -> (u16, Value) {
    let _one = RUNNING.lock().await;
    let Some(w) = wanted(b).filter(|w| w.md5 == md5) else { return (409, json!({ "error": "Another map is selected now." })) };
    let head = json!({ "md5": w.md5, "rate": w.rate, "od": w.od });
    let Some(path) = crate::skin::selected_chart(b) else { return (404, json!({ "error": "Couldn't find this map." })) };
    rated(b, head, &path, w.od, w.convert).await
}

// the map the rate changer has open, at any rate it can make
pub(crate) async fn at_rate(b: &Arc<Bridge>, md5: &str, rate: f64) -> (u16, Value) {
    let Some(rate) = crate::rate::checked(rate) else { return (400, json!({ "error": crate::rate::RANGE_ERROR })) };
    let Some(src) = crate::cut::source(md5) else { return (404, json!({ "error": "This map isn't open here anymore." })) };
    let _one = RUNNING.lock().await;
    rated(b, json!({ "md5": md5, "rate": rate, "od": null }), &src.chart, None, None).await
}

// the chart selected in Etterna, turned into the .osu it would be, as Mania Tracker rates it
pub(crate) async fn etterna(b: &Arc<Bridge>, chart: &str) -> (u16, Value) {
    let _one = RUNNING.lock().await;
    let moved = || (409, json!({ "error": "Another chart is selected now." }));
    let Some(e) = b.st().reader.etterna.clone() else { return moved() };
    if e.pointer("/chart/key").and_then(Value::as_str) != Some(chart) {
        return moved();
    }
    let rate = crate::game::etterna_rate(&e);
    let head = json!({ "chart": chart, "rate": rate });
    let key = format!("ett:{chart}|{rate}");
    if let Some(v) = kept(b, &key) {
        return (200, v);
    }
    let Some(file) = e.pointer("/song/file").and_then(Value::as_str) else { return (404, json!({ "error": "Couldn't find this chart." })) };
    let file = file.to_string();
    let found = tokio::task::spawn_blocking(move || crate::etterna::song_file(&crate::etterna::locate()?, &file)).await.ok().flatten();
    let Some(path) = found else { return (404, json!({ "error": "Couldn't find this chart." })) };
    let Ok(bytes) = crate::read_capped(&path, crate::MAX_CHART_BYTES).await else { return (404, json!({ "error": "Couldn't read this chart." })) };
    let text = String::from_utf8_lossy(&bytes);
    let extension = path.extension().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
    let (osu, exact) = if extension.eq_ignore_ascii_case("osu") {
        (Some(text.into_owned()), None)
    } else {
        let want = crate::etterna::chart::Wanted {
            keys: e.pointer("/chart/keys").and_then(Value::as_u64).unwrap_or(0) as usize,
            difficulty: crate::game::etterna_difficulty(&e).unwrap_or("Edit"),
            meter: e.pointer("/chart/meter").and_then(Value::as_i64).unwrap_or(0),
        };
        let exact = crate::etterna::chart::calc_rows(&text, &extension, &want).map(|(masks, times)| Exact { masks, times, keys: want.keys });
        (crate::etterna::chart::to_osu(&text, &extension, &want), exact)
    };
    let Some(osu) = osu else { return (422, json!({ "error": "Couldn't read this chart." })) };
    rate_text(b, key, head, osu, rate, None, exact).await
}

// an Etterna chart's rows as its calc is given them, for the MSD from them rather than the .osu
struct Exact {
    masks: Vec<u32>,
    times: Vec<f32>,
    keys: usize,
}

// Etterna's MSD for each skillset at a rate, as its song select has it: MinaCalc's for every tenth
// from 0.7x to 2x, read off as Steps::GetMSD does, on a line between the two tenths around the
// rate and scaled from the nearest end outside them. In leoblack_ett::OFFICIAL_OUTPUT_ORDER
pub(crate) fn etterna_msd(masks: &[u32], times: &[f32], keys: usize, rate: f64) -> Option<[f64; 8]> {
    let table = leoblack_ett::native::run_all_rates(leoblack_ett::EttVersion::V0750, keys as i32, masks, times).ok()?;
    // in f32, as Etterna works it out
    let rate = rate as f32;
    let tenths = rate * 10.0;
    let at = |i: i32| table[(i - 7).clamp(0, 13) as usize];
    let mut out = [0.0; 8];
    for (ss, v) in out.iter_mut().enumerate() {
        let msd = if rate > 2.0 {
            let d = at(20)[ss];
            d + d * ((rate - 2.0) * 0.5)
        } else if rate < 0.7 {
            let d = at(7)[ss];
            (d - d * (0.7 - rate)).max(0.0)
        } else {
            let (low, part) = (tenths as i32, tenths % 1.0);
            let l = at(low)[ss];
            if part == 0.0 { l } else { l + (at(low + 1)[ss] - l) * part }
        };
        *v = msd as f64;
    }
    out.iter().all(|v| v.is_finite()).then_some(out)
}

fn kept(b: &Bridge, key: &str) -> Option<Value> {
    b.st().dans.done.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone())
}

// `head` names the md5 and rate, the file has to match it
async fn rated(b: &Arc<Bridge>, head: Value, path: &std::path::Path, od: Option<&str>, convert: Option<&str>) -> (u16, Value) {
    let md5 = head["md5"].as_str().unwrap_or_default().to_string();
    let rate = head["rate"].as_f64().unwrap_or(1.0);
    let key = format!("{md5}|{rate}|{}|{}", od.unwrap_or(""), convert.unwrap_or(""));
    if let Some(v) = kept(b, &key) {
        return (200, v);
    }
    let Ok(bytes) = crate::read_capped(path, crate::MAX_CHART_BYTES).await else { return (404, json!({ "error": "Couldn't read this map." })) };
    if crate::replays::md5_hex(&bytes) != md5 {
        return (409, json!({ "error": "The map changed." }));
    }
    let mut text = String::from_utf8_lossy(&bytes).into_owned();
    if let Some(m) = convert {
        let Some(t) = converted(&text, m) else { return (422, json!({ "error": "Couldn't rate this map." })) };
        text = t;
    }
    rate_text(b, key, head, text, rate, od, None).await
}

// the chart lazer's Invert ("IN") or Hold Off ("HO") makes of a map, as a .osu
fn converted(text: &str, acronym: &str) -> Option<String> {
    let mut chart = crate::beatmap::parse_chart(text).ok()?;
    chart.timing_points.sort_by(|a, b| a.time.total_cmp(&b.time));
    let mods = [crate::judge::Mod { acronym: acronym.into(), seed: None }];
    let mut notes = crate::judge::apply_mods(&chart.notes, chart.keys, &mods, &chart.timing_points);
    notes.sort_by(|a, b| a.time.total_cmp(&b.time).then(a.column.cmp(&b.column)));
    let mut out = String::with_capacity(text.len());
    let mut section = "";
    for line in text.lines() {
        let l = line.trim();
        if l.starts_with('[') && l.ends_with(']') {
            section = l;
        } else if section == "[HitObjects]" {
            continue;
        } else if acronym == "IN" && section == "[Events]" && matches!(l.split(',').next().map(str::trim), Some("2" | "Break")) {
            // Invert clears the breaks
            continue;
        }
        out += line;
        out.push('\n');
        if l == "[HitObjects]" {
            for n in &notes {
                let x = (n.column * 512 + 256) / chart.keys;
                let (time, end) = (n.time as i64, n.end_time.round() as i64);
                // two notes at one time leave no room for a hold
                out += &if end > time { format!("{x},192,{time},128,0,{end}:0:0:0:0:\n") } else { format!("{x},192,{time},1,0,0:0:0:0:\n") };
            }
        }
    }
    Some(out)
}

async fn rate_text(b: &Arc<Bridge>, key: String, head: Value, text: String, rate: f64, od: Option<&str>, exact: Option<Exact>) -> (u16, Value) {
    let od = match od {
        Some("HR") => Some(dan_calc::PlayedOd::Hr),
        Some("EZ") => Some(dan_calc::PlayedOd::Ez),
        _ => None,
    };
    let options = dan_calc::Options { rate, od, ..Default::default() };
    let density = crate::beatmap::parse_chart(&text).ok().and_then(|c| density(&c.notes));
    let Some((Ok(e), etterna)) = estimate(text, options, exact).await else { return (422, json!({ "error": "Couldn't rate this map." })) };

    let dan = |d: &dan_calc::Dan| json!({ "label": d.display_name, "ln": d.family == dan_calc::Family::Ln });
    // as the site: the other family's dan only on a hybrid
    let other = match e.primary.as_ref().map(|d| d.family).filter(|_| e.hybrid) {
        Some(dan_calc::Family::Rice) => e.ln.as_ref(),
        Some(dan_calc::Family::Ln) => e.rice.as_ref(),
        None => None,
    };
    let value = |name: &str| e.msd.as_ref().and_then(|m| m.iter().find(|(k, _)| k == name)).map(|(_, v)| *v).filter(|v| v.is_finite() && *v > 0.0);
    // as the site: an LN chart's headline is the higher of Overall and LN, since Overall never sees a tail
    let ln = value("LN").filter(|_| e.primary.as_ref().is_some_and(|d| d.family == dan_calc::Family::Ln));
    let overall = etterna.map(|v| v[0]).filter(|v| *v > 0.0);
    let (msd, msd_ln) = match (overall.or(value("Overall")), ln) {
        (overall, Some(ln)) if overall.is_none_or(|o| ln > o) => (Some(ln), true),
        (overall, _) => (overall, false),
    };
    let mut v = head;
    v["dan"] = e.primary.as_ref().map(dan).into();
    v["other"] = other.map(dan).into();
    v["msd"] = msd.into();
    // the site's skillsets for it, each with the patterns under it the chart has, strongest first:
    // Stream over bracket as { id: "stream", tags: ["bracket"] }. From Etterna's own MSD on an Etterna chart
    let tiles = match etterna {
        Some(m) => e.tile_tags_for_msd(&leoblack_ett::OFFICIAL_OUTPUT_ORDER.iter().zip(m).map(|(k, v)| (k.to_string(), v)).collect::<Vec<_>>()),
        None => e.tile_tags.clone(),
    };
    v["tiles"] = tiles.into_iter().map(|(id, tags)| json!({ "id": id, "tags": tags })).collect::<Vec<_>>().into();
    v["msdLn"] = msd_ln.into();
    v["density"] = density.into();
    let mut s = b.st();
    s.dans.done.push_front((key, v.clone()));
    s.dans.done.truncate(KEEP);
    (200, v)
}

// how many notes there are along the map, from its first note to its last, as Mania Tracker draws
// it under a map's preview: smoothed, the busiest stretch 1
fn density(notes: &[crate::beatmap::Note]) -> Option<Value> {
    const BUCKETS: usize = 96;
    let from = notes.iter().map(|n| n.time).fold(f64::INFINITY, f64::min);
    let to = notes.iter().map(|n| n.end_time.max(n.time)).fold(f64::NEG_INFINITY, f64::max);
    if !(to > from) {
        return None;
    }
    let width = (to - from) / BUCKETS as f64;
    let bucket = |t: f64| (((t - from) / width) as usize).min(BUCKETS - 1);
    let mut counts = [0.0f64; BUCKETS];
    for n in notes {
        let start = bucket(n.time);
        counts[start] += if n.is_hold { 0.75 } else { 1.0 };
        if n.is_hold && n.end_time > n.time {
            for c in &mut counts[start..=bucket(n.end_time).max(start)] {
                *c += 0.18;
            }
        }
    }
    let smoothed: Vec<f64> = (0..BUCKETS)
        .map(|i| {
            let prev = if i > 0 { counts[i - 1] } else { counts[i] };
            let next = counts.get(i + 1).copied().unwrap_or(counts[i]);
            prev * 0.25 + counts[i] * 0.5 + next * 0.25
        })
        .collect();
    let max = smoothed.iter().copied().fold(0.0, f64::max);
    if max <= 0.0 {
        return None;
    }
    let values: Vec<f64> = smoothed.iter().map(|v| ((v / max).powf(0.72) * 1000.0).round() / 1000.0).collect();
    Some(json!({ "from": from, "to": to, "values": values }))
}

type Rated = (Result<dan_calc::Estimate, dan_calc::Error>, Option<[f64; 8]>);
type Job = (String, dan_calc::Options, Option<Exact>, tokio::sync::oneshot::Sender<Rated>);

// always on the same thread: glibc gives each thread its own arena and keeps what a big chart
// freed in it, so a new blocking thread each time would hold on to tens of MB
async fn estimate(text: String, options: dan_calc::Options, exact: Option<Exact>) -> Option<Rated> {
    static WORKER: std::sync::OnceLock<std::sync::mpsc::Sender<Job>> = std::sync::OnceLock::new();
    let worker = WORKER.get_or_init(|| {
        keep_big_blocks_apart();
        let (send, jobs) = std::sync::mpsc::channel::<Job>();
        std::thread::Builder::new()
            .name("dan".into())
            .spawn(move || {
                for (text, options, exact, done) in jobs {
                    let e = dan_calc::estimate(&text, &options);
                    drop(text);
                    let msd = exact.and_then(|x| etterna_msd(&x.masks, &x.times, x.keys, options.rate));
                    give_back();
                    let _ = done.send((e, msd));
                }
            })
            .expect("dan thread");
        send
    });
    let (done, result) = tokio::sync::oneshot::channel();
    worker.send((text, options, exact, done)).ok()?;
    result.await.ok()
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
extern "C" {
    fn malloc_trim(pad: usize) -> i32;
    fn mallopt(param: i32, value: i32) -> i32;
}

// glibc raises its mmap threshold each time a big block is freed, and MinaCalc's big blocks then
// stay in the heap after a chart: keeping it at its default 128 KB hands them back as they're freed
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn keep_big_blocks_apart() {
    const M_MMAP_THRESHOLD: i32 = -3;
    // SAFETY: a malloc setting, safe to change at any time
    unsafe { mallopt(M_MMAP_THRESHOLD, 128 * 1024) };
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn give_back() {
    // SAFETY: only hands free memory back to the system
    unsafe { malloc_trim(0) };
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
fn keep_big_blocks_apart() {}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
fn give_back() {}

#[cfg(test)]
mod tests {
    use serde_json::json;

    // a minute of 4K jumpstream at 170 bpm
    fn chart() -> String {
        let mut text = String::from(
            "osu file format v14\n\n[General]\nAudioFilename: audio.mp3\nMode: 3\n\n[Metadata]\nTitle:t\nArtist:a\nVersion:v\n\n[Difficulty]\nCircleSize:4\nOverallDifficulty:8\nHPDrainRate:8\n\n[TimingPoints]\n0,352.941176470588,4,1,0,100,1,0\n\n[HitObjects]\n",
        );
        let x = [64, 192, 320, 448];
        for i in 0..680 {
            let t = 1000 + i * 88;
            text += &format!("{},192,{t},1,0,0:0:0:0:\n", x[i % 4]);
            if i % 2 == 0 {
                text += &format!("{},192,{t},1,0,0:0:0:0:\n", x[(i + 2) % 4]);
            }
        }
        text
    }

    #[tokio::test]
    async fn selected_map() {
        let (b, dir) = crate::auth::tests::test_bridge("http://127.0.0.1:9");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("map.osu");
        std::fs::write(&file, chart()).unwrap();
        let md5 = crate::replays::md5_hex(chart().as_bytes());
        let select = |rate: f64, mods: &[&str]| {
            let mut s = b.st();
            s.reader.last_frame = Some(json!({ "client": "lazer", "files": { "beatmap": file.to_string_lossy() } }));
            s.reader.map = Some(json!({ "md5": md5, "rate": rate, "od": null, "mods": mods }));
        };

        select(1.0, &[]);
        assert_eq!(super::selected(&b, "0123456789abcdef0123456789abcdef").await.0, 409);
        let (status, one) = super::selected(&b, &md5).await;
        assert_eq!(status, 200, "{one}");
        assert!(one["msd"].as_f64().is_some_and(|m| m > 10.0), "{one}");
        assert!(one["dan"]["label"].is_string(), "{one}");
        assert!(one["tiles"][0]["id"].is_string() && one["tiles"][0]["tags"].is_array(), "{one}");
        let values = one["density"]["values"].as_array().unwrap();
        assert_eq!(values.len(), 96);
        assert!(values.iter().all(|v| v.as_f64().is_some_and(|v| (0.0..=1.0).contains(&v))) && values.iter().any(|v| v == 1.0), "{one}");
        assert!(one["density"]["to"].as_f64() > one["density"]["from"].as_f64(), "{one}");

        select(1.3, &[]);
        let (_, faster) = super::selected(&b, &md5).await;
        assert_eq!(faster["rate"], 1.3);
        assert!(faster["msd"].as_f64() > one["msd"].as_f64(), "{faster}");

        // the same map at 1x again comes from what was kept
        select(1.0, &[]);
        assert_eq!(super::selected(&b, &md5).await.1, one);

        select(1.0, &["IN"]);
        let (_, inverted) = super::selected(&b, &md5).await;
        assert!(inverted["msd"].is_number() && inverted["dan"]["ln"] == true, "{inverted}");
        select(1.0, &[]);
        assert_eq!(super::selected(&b, &md5).await.1, one);

        select(1.0, &["HO"]);
        let (_, hold_off) = super::selected(&b, &md5).await;
        // no long notes in it, so it's the same chart
        assert_eq!(hold_off, one);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn invert_and_hold_off_make_their_charts() {
        let text = "osu file format v14\n\n[General]\nMode: 3\n\n[Events]\n2,1500,4000\n\n[Difficulty]\nCircleSize:4\n\n[TimingPoints]\n0,400,4,1,0,100,1,0\n\n[HitObjects]\n448,192,1000,1,0,0:0:0:0:\n64,192,1000,128,0,1300:0:0:0:0:\n64,192,2000,1,0,0:0:0:0:\n448,192,1100,1,0,0:0:0:0:\n64,192,2000,1,0,0:0:0:0:\n";
        let out = super::converted(text, "IN").unwrap();
        assert!(!out.contains("1500,4000"));
        assert!(out.ends_with("[HitObjects]\n64,192,1000,128,0,1900:0:0:0:0:\n448,192,1000,128,0,1050:0:0:0:0:\n64,192,2000,1,0,0:0:0:0:\n"), "{out}");
        let out = super::converted(text, "HO").unwrap();
        assert!(out.contains("2,1500,4000"));
        assert_eq!(out.split_once("[HitObjects]\n").unwrap().1, "64,192,1000,1,0,0:0:0:0:\n448,192,1000,1,0,0:0:0:0:\n448,192,1100,1,0,0:0:0:0:\n64,192,2000,1,0,0:0:0:0:\n64,192,2000,1,0,0:0:0:0:\n");
    }
}
