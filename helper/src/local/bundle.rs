// Many saved plays sent in two requests, where the site takes them: one says what they are, one carries
// the files it asked for. Whatever comes back unfinished goes one by one, as every play did before.

use std::io::Write;

use super::*;
use crate::types::Blob;

// at once, so some are stored while the next go up
pub(super) const BUNDLES: usize = 4;
// until one got through, so a network that can't carry them shows it soon
pub(super) const FIRST: usize = 25;
const TRIES: u32 = 20;
const TRY_AGAIN_MS: i64 = if cfg!(test) { 50 } else { 10_000 };

struct Ready {
    id: String,
    manifest: Value,
    replay: Bytes,
    // None for a map that isn't here
    chart: Option<Arc<Chart>>,
    submission: String,
}

struct Chart {
    sha256: String,
    plain: u64,
    gz: Bytes,
}

struct File {
    submission: String,
    asset: &'static str,
    gz: bool,
    bytes: Bytes,
}

fn read_chart(file: &Path, md5: &str) -> Result<Arc<Chart>, String> {
    let bytes = crate::read_capped_sync(file, crate::MAX_CHART_BYTES).map_err(|e| e.to_string())?;
    if replays::md5_hex(&bytes) != md5 {
        return Err("The map changed since it was found.".into());
    }
    let mut gz = flate2::write::GzEncoder::new(vec![], flate2::Compression::default());
    let gz = gz.write_all(&bytes).and_then(|()| gz.finish()).map_err(|e| e.to_string())?;
    Ok(Arc::new(Chart { sha256: replays::sha256_hex(&bytes), plain: bytes.len() as u64, gz: gz.into() }))
}

fn read(b: &Arc<Bridge>, p: &Saved, charts: &mut HashMap<String, Result<Arc<Chart>, String>>) -> Result<Ready, String> {
    let replay = crate::read_capped_sync(&p.replay, crate::MAX_REPLAY_BYTES).map_err(|e| e.to_string())?;
    if replays::sha256_hex(&replay) != p.id {
        return Err("The replay changed since it was found.".into());
    }
    let chart = match &p.chart {
        Some(file) => Some(charts.entry(p.md5.clone()).or_insert_with(|| read_chart(file, &p.md5)).clone()?),
        None => None,
    };
    let blob = |sha256: &str, byte_length| Blob { sha256: sha256.into(), byte_length, file: String::new(), md5: None, source: None, played_at: None };
    let mut item = item_of(b, p);
    item.replay = Some(Blob { played_at: Some(crate::iso_from_ms(p.at)), ..blob(&p.id, replay.len() as u64) });
    item.chart = chart.as_ref().map(|c| Blob { md5: Some(p.md5.clone()), ..blob(&c.sha256, c.plain) });
    Ok(Ready { id: p.id.clone(), manifest: queue::manifest(&item, false), replay: replay.into(), chart, submission: String::new() })
}

// a big-endian length, that much JSON about the files, then the files
fn pack(files: &[File]) -> Bytes {
    let head = json!({ "files": files.iter().map(|f| {
        let mut o = json!({ "submission_id": f.submission, "asset": f.asset, "byte_length": f.bytes.len() });
        if f.gz {
            o["encoding"] = "gzip".into();
        }
        o
    }).collect::<Vec<_>>() })
    .to_string();
    let mut out = Vec::with_capacity(4 + head.len() + files.iter().map(|f| f.bytes.len()).sum::<usize>());
    out.extend((head.len() as u32).to_be_bytes());
    out.extend(head.as_bytes());
    for f in files {
        out.extend_from_slice(&f.bytes);
    }
    out.into()
}

enum Answer {
    Plays(Vec<Value>),
    // after a wait
    Again,
    // not in bundles, one by one says why
    No,
}

async fn ask(b: &Arc<Bridge>, path: &str, req: Req) -> Answer {
    let wait = |ms: i64| b.st().local.wait(ms);
    match api(b, path, req).await {
        Ok(res) if res.ok() => match res.json().get_mut("plays").map(Value::take) {
            Some(Value::Array(plays)) => Answer::Plays(plays),
            _ => Answer::No,
        },
        Ok(res) => {
            let body = res.json();
            let code = body.pointer("/error/code").and_then(Value::as_str).unwrap_or("");
            log!("local plays: {path} answered {} {code}", res.status);
            if res.status != 429 && res.status < 500 && code != "incomplete_body" {
                return Answer::No;
            }
            let after = res.header("retry-after").and_then(|v| v.trim().parse::<i64>().ok());
            wait(after.map_or(TRY_AGAIN_MS, |s| s.clamp(1, 3600) * 1000));
            Answer::Again
        }
        Err(Fail::Conn(status, message)) => {
            auth::set_connection(b, status, Some(message));
            Answer::Again
        }
        Err(Fail::Other(message)) => {
            log!("local plays: {path}: {message}");
            if message == auth::TIMED_OUT {
                return Answer::No;
            }
            wait(TRY_AGAIN_MS);
            Answer::Again
        }
    }
}

// takes out the plays the site has nothing to ask for, and says which files the others need: the maps
// first, each once
fn sort_out(b: &Arc<Bridge>, left: &mut Vec<Ready>, answers: &[Value], out: &mut Vec<(String, Uploaded)>) -> Vec<File> {
    let (mut maps, mut plays, mut mapped) = (vec![], vec![], HashSet::new());
    for (mut r, a) in std::mem::take(left).into_iter().zip(answers) {
        let text = |at: &str| a.pointer(at).and_then(Value::as_str);
        let Some(submission) = text("/submission_id") else {
            let code = text("/error/code").unwrap_or("");
            out.push(if a.pointer("/error/retryable") == Some(&Value::Bool(true)) {
                // no room for it now: the player's day is used up, or the site has a lot of theirs to go through
                b.st().local.wait(if code == "too_many_incomplete_submissions" { 30_000 } else { 3_600_000 });
                (r.id, Uploaded::Later)
            } else {
                (r.id, Uploaded::Over(end(None, None, code, text("/error/message").map(String::from), osu_score(a))))
            });
            continue;
        };
        if text("/state") != Some("awaiting_assets") {
            out.push((r.id, Uploaded::Sent(submission.into())));
            continue;
        }
        r.submission = submission.into();
        if queue::needs(a, "beatmap") {
            let Some(c) = &r.chart else {
                out.push((r.id, Uploaded::Alone));
                continue;
            };
            if mapped.insert(c.sha256.clone()) {
                maps.push(File { submission: submission.into(), asset: "beatmap", gz: true, bytes: c.gz.clone() });
            }
        }
        if queue::needs(a, "replay") {
            plays.push(File { submission: submission.into(), asset: "replay", gz: false, bytes: r.replay.clone() });
        }
        left.push(r);
    }
    maps.append(&mut plays);
    maps
}

fn split(files: Vec<File>, max_bytes: usize) -> Vec<Bytes> {
    let (mut out, mut some, mut size) = (vec![], vec![], 0);
    for f in files {
        if !some.is_empty() && size + f.bytes.len() > max_bytes {
            out.push(pack(&std::mem::take(&mut some)));
            size = 0;
        }
        size += f.bytes.len();
        some.push(f);
    }
    if !some.is_empty() {
        out.push(pack(&some));
    }
    out
}

async fn my_turn(b: &Arc<Bridge>, number: u64) -> bool {
    loop {
        match turn(b, number) {
            Turn::Gone => return false,
            Turn::Send => return true,
            _ => tokio::time::sleep(Duration::from_millis(250)).await,
        }
    }
}

// what became of each play. The ones left Alone are for the ordinary way
pub(super) async fn send(b: &Arc<Bridge>, number: u64, plays: Vec<Saved>, max_bytes: usize) -> Vec<(String, Uploaded)> {
    let mut out = vec![];
    let b2 = b.clone();
    let ids: Vec<String> = plays.iter().map(|p| p.id.clone()).collect();
    let read = tokio::task::spawn_blocking(move || {
        let mut charts = HashMap::new();
        let read = |p: Saved| {
            let r = read(&b2, &p, &mut charts);
            (p, r)
        };
        plays.into_iter().map(read).collect::<Vec<_>>()
    })
    .await;
    let Ok(read) = read else { return ids.into_iter().map(|id| (id, Uploaded::Alone)).collect() };
    let mut left = vec![];
    for (p, r) in read {
        match r {
            Ok(r) if r.replay.len() > max_bytes || r.chart.as_ref().is_some_and(|c| c.gz.len() > max_bytes) => out.push((p.id, Uploaded::Alone)),
            Ok(r) => left.push(r),
            Err(e) => {
                log!("{}: {e}", p.title);
                out.push((p.id, Uploaded::Over(("failed", Some(e)))));
            }
        }
    }
    let mut tries = 0;
    while !left.is_empty() && tries < TRIES {
        tries += 1;
        if !my_turn(b, number).await {
            out.extend(left.drain(..).map(|r| (r.id, Uploaded::Gone)));
            break;
        }
        let mut req = Req::json(reqwest::Method::POST, &json!({ "plays": left.iter().map(|r| &r.manifest).collect::<Vec<_>>() }));
        // the site can have a map to read for each
        req.timeout = Duration::from_secs(90);
        let answers = match ask(b, "/local-imports/reserve", req).await {
            Answer::Plays(answers) if answers.len() == left.len() => answers,
            Answer::Again => continue,
            _ => break,
        };
        let files = sort_out(b, &mut left, &answers, &mut out);
        let mut again = false;
        for body in split(files, max_bytes) {
            if !my_turn(b, number).await {
                again = true;
                break;
            }
            // 15s plus 32 KB/s, as for one file
            let timeout = Duration::from_secs(15) + Duration::from_millis(body.len() as u64 / 32);
            let plays = match ask(b, "/local-imports/files", queue::put_req(body, timeout)).await {
                Answer::Plays(plays) => plays,
                Answer::Again => {
                    again = true;
                    break;
                }
                Answer::No => break,
            };
            for p in plays {
                let text = |k: &str| p.get(k).and_then(Value::as_str).unwrap_or("");
                if ["awaiting_assets", "gone", ""].contains(&text("state")) {
                    continue;
                }
                if let Some(at) = left.iter().position(|r| r.submission == text("submission_id")) {
                    let r = left.swap_remove(at);
                    out.push((r.id, Uploaded::Sent(r.submission)));
                }
            }
        }
        if !again {
            break;
        }
    }
    out.extend(left.into_iter().map(|r| (r.id, Uploaded::Alone)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    // plays on disk, five to a map, as a search would have found them
    fn saved(root: &Path, n: usize) -> Vec<Saved> {
        std::fs::create_dir_all(root).unwrap();
        (0..n)
            .map(|i| {
                let (replay, chart) = (root.join(format!("{i}.osr")), root.join(format!("{}.osu", i / 5)));
                let bytes = format!("replay {i} ").repeat(1000);
                let osu = format!("osu file format v14\n[General]\nMode: 3\n{}", format!("{},192,1000,1,0\n", i / 5).repeat(500));
                std::fs::write(&replay, &bytes).unwrap();
                std::fs::write(&chart, &osu).unwrap();
                Saved {
                    id: replays::sha256_hex(bytes.as_bytes()),
                    client: "stable".into(),
                    at: 1_700_000_000_000 + i as i64 * 1000,
                    md5: replays::md5_hex(osu.as_bytes()),
                    title: format!("play {i}"),
                    replay,
                    chart: Some(chart),
                    ..Default::default()
                }
            })
            .collect()
    }

    fn connect(b: &Arc<Bridge>, origin: &str, key: crate::types::Key, token: &str, prefix: &str, local: Value) {
        let mut s = b.st();
        s.config.key = Some(key);
        s.config.connection = Some(Default::default());
        s.connection.status = "connected".into();
        s.access_token = Some(token.into());
        s.access_expires_at = now_ms() + 3_600_000;
        s.caps = Some(json!({ "issuer": origin, "api_prefix": prefix, "local_import": local }));
    }

    async fn over(b: &Arc<Bridge>) {
        for _ in 0..12_000 {
            if !b.st().local.busy() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("never over");
    }

    #[derive(Default)]
    struct Site {
        // by submission: the manifest, whether its replay came
        plays: Vec<(Value, bool)>,
        maps: HashSet<String>,
        reserves: Vec<usize>,
        uploads: usize,
        by_itself: usize,
    }

    #[tokio::test]
    async fn many_at_once() {
        use axum::extract::{Path as Part, State};
        use axum::http::StatusCode;
        use axum::routing::{post, put};
        use std::io::Read;
        type S = State<Arc<Mutex<Site>>>;

        let app = axum::Router::new()
            .route("/api/local-imports/reserve", post(|State(st): S, q: String| async move {
                let q: Value = serde_json::from_str(&q).unwrap();
                let mut s = st.lock().unwrap();
                let plays = q["plays"].as_array().unwrap();
                s.reserves.push(plays.len());
                let answers: Vec<Value> = plays.iter().map(|m| {
                    assert_eq!(m["capture_kind"], "local_import");
                    if m["observed"]["finished_at"] == crate::iso_from_ms(1_700_000_003_000) {
                        return json!({ "submission_id": null, "state": null, "error": { "code": "chart_unavailable", "message": "No.", "retryable": false } });
                    }
                    let at = s.plays.iter().position(|(p, _)| p["replay"] == m["replay"]).unwrap_or_else(|| {
                        s.plays.push((m.clone(), false));
                        s.plays.len() - 1
                    });
                    json!({
                        "submission_id": at.to_string(), "state": "awaiting_assets", "error": null,
                        "needs_replay": !s.plays[at].1, "needs_beatmap": !s.maps.contains(m["chart"]["md5"].as_str().unwrap()),
                    })
                }).collect();
                json!({ "plays": answers }).to_string()
            }))
            .route("/api/local-imports/files", put(|State(st): S, body: Bytes| async move {
                let mut s = st.lock().unwrap();
                s.uploads += 1;
                if s.uploads == 1 {
                    return (StatusCode::BAD_GATEWAY, String::new());
                }
                assert!(body.len() < 80_000, "{}", body.len());
                let head = 4 + u32::from_be_bytes(body[..4].try_into().unwrap()) as usize;
                let files: Value = serde_json::from_slice(&body[4..head]).unwrap();
                let (mut at, mut answers, mut mapped) = (head, vec![], HashSet::new());
                for f in files["files"].as_array().unwrap() {
                    let end = at + f["byte_length"].as_u64().unwrap() as usize;
                    let id: usize = f["submission_id"].as_str().unwrap().parse().unwrap();
                    if f["asset"] == "beatmap" {
                        let mut osu = vec![];
                        flate2::read::GzDecoder::new(&body[at..end]).read_to_end(&mut osu).unwrap();
                        assert_eq!(s.plays[id].0["chart"]["sha256"], replays::sha256_hex(&osu));
                        // two bundles on their way can bring the same one, a bundle never twice
                        let md5 = replays::md5_hex(&osu);
                        assert!(mapped.insert(md5.clone()));
                        s.maps.insert(md5);
                    } else {
                        assert_eq!(s.plays[id].0["replay"]["sha256"], replays::sha256_hex(&body[at..end]));
                        // the last one never settles here
                        s.plays[id].1 = id != 3;
                        answers.push(json!({ "submission_id": id.to_string(), "state": if id == 3 { "awaiting_assets" } else { "queued" } }));
                    }
                    at = end;
                }
                assert_eq!(at, body.len());
                (StatusCode::OK, json!({ "plays": answers }).to_string())
            }))
            .route("/api/submissions", post(|State(st): S, m: String| async move {
                let m: Value = serde_json::from_str(&m).unwrap();
                let mut s = st.lock().unwrap();
                s.by_itself += 1;
                assert_eq!(s.plays[3].0["replay"], m["replay"]);
                json!({ "submission_id": "3", "state": "awaiting_assets", "needs_replay": true, "needs_beatmap": false, "replay_upload_path": "/api/submissions/3/replay" }).to_string()
            }))
            .route("/api/submissions/{id}/replay", put(|Part(id): Part<String>| async move { json!({ "submission_id": id, "state": "queued" }).to_string() }))
            .route("/api/local-imports/status", post(|q: String| async move {
                let q: Value = serde_json::from_str(&q).unwrap();
                let all: Vec<Value> = q["submission_ids"].as_array().unwrap().iter().map(|id| json!({ "submission_id": id, "state": "accepted", "review": "clear" })).collect();
                json!({ "submissions": all }).to_string()
            }));
        let site = Arc::new(Mutex::new(Site::default()));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let app = app.with_state(site.clone());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let (b, dir) = crate::auth::tests::test_bridge(&origin);
        let plays = saved(&dir.join("osu"), 60);
        // changed since the search
        std::fs::write(&plays[7].replay, "another").unwrap();
        connect(&b, &origin, crate::auth::tests::new_key(), "t", "/api", json!({
            "enabled": true, "reservations_per_minute": 600, "status_max_items": 1000, "status_poll_seconds": 1,
            "bundle": { "max_plays": 40, "max_bytes": 70_000 },
        }));
        b.st().local.plays = plays.iter().map(|p| (p.id.clone(), p.clone())).collect();
        assert!(super::super::send(&b, plays.iter().map(|p| p.id.clone()).collect()));
        over(&b).await;

        let results: HashMap<String, (String, Option<String>)> = b.st().local.job.as_ref().unwrap().results.iter().map(|(id, r, why)| (id.clone(), (r.clone(), why.clone()))).collect();
        assert_eq!(results.len(), 60);
        assert_eq!(results.values().filter(|(r, _)| r == "sent").count(), 58);
        assert_eq!(results[&plays[3].id], ("failed".into(), Some("No.".into())));
        assert_eq!(results[&plays[7].id].0, "failed");
        {
            let s = site.lock().unwrap();
            assert_eq!((s.maps.len(), s.by_itself), (12, 1));
            assert!(s.reserves.iter().all(|n| *n <= 25) && s.reserves.len() <= 6, "{:?}", s.reserves);
        }
        server.abort();
        std::fs::remove_dir_all(dir).ok();
    }

    // against the backend's own code, see the mania-hub repo's local-notes/bundle-bench/site.ts
    #[tokio::test]
    #[ignore = "needs a site to send to"]
    async fn to_a_site() {
        let origin = std::env::var("SITE").unwrap();
        let count = std::env::var("PLAYS").map_or(4779, |n| n.parse().unwrap());
        let (b, dir) = crate::auth::tests::test_bridge(&origin);
        let key = crate::auth::tests::new_key();
        let http = reqwest::Client::new();
        let caps: Value = http.post(format!("{origin}/test/connect")).body(serde_json::to_string(&key).unwrap()).send().await.unwrap().json().await.unwrap();
        let plays: Vec<Saved> = std::fs::read_dir(std::env::var("REPLAYS").unwrap()).unwrap().flatten().take(count).filter_map(|e| {
            let mut p = read_replay(&e.path())?;
            p.chart = Some(e.path().with_file_name("../charts").join(format!("{}.osu", p.md5)));
            Some(p)
        }).collect();
        connect(&b, &origin, key, "cmp_at_bench", caps["api_prefix"].as_str().unwrap(), caps["local_import"].clone());
        if std::env::var("ONE_BY_ONE").is_ok() {
            b.st().caps.as_mut().unwrap()["local_import"]["bundle"] = Value::Null;
        }
        b.st().local.plays = plays.iter().map(|p| (p.id.clone(), p.clone())).collect();
        let at = std::time::Instant::now();
        assert!(super::super::send(&b, plays.iter().map(|p| p.id.clone()).collect()));
        loop {
            let (sent, results) = b.st().local.job.as_ref().map(|j| (j.sent.len() + j.held.len(), j.results.clone())).unwrap();
            if sent + results.len() >= plays.len() {
                println!("{} plays sent in {:.1}s, {} with a result: {:?}", plays.len(), at.elapsed().as_secs_f64(), results.len(), results.first());
                break;
            }
            assert!(at.elapsed().as_secs() < 600, "{sent} and {}", results.len());
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        std::fs::remove_dir_all(dir).ok();
    }
}
