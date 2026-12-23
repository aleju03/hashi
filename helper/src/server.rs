use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{header, HeaderValue, Method, Response, StatusCode};
use axum::Router;
use bytes::Bytes;
use serde_json::Value;
use tokio::sync::{broadcast, oneshot};

use crate::auth::{self, Attempt};
use crate::{analysis, autostart, leaderboard, log, practice, presence, queue, replays, update, Bridge, COUNTER_PATH, DEFAULT_PORT};

// built in for releases, read from disk in debug builds so edits show up right away
#[derive(rust_embed::Embed)]
#[folder = "../counter/"]
struct Counter;

const WINDOW_ACTIONS: [&str; 8] = ["show", "hide", "minimize", "maximize", "close", "drag", "resize", "opened"];

fn counter_type(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "css" => "text/css",
        "js" => "text/javascript",
        "json" => "application/json",
        "png" => "image/png",
        "svg" => "image/svg+xml",
        "woff2" => "font/woff2",
        "txt" => "text/plain",
        _ => "application/octet-stream",
    }
}

fn empty(code: u16) -> Response<Body> {
    Response::builder().status(code).body(Body::empty()).unwrap()
}

fn json(code: u16, value: &serde_json::Value) -> Response<Body> {
    Response::builder().status(code).header(header::CONTENT_TYPE, "application/json").body(Body::from(value.to_string())).unwrap()
}

fn saved(b: &Bridge, ok: bool) -> Response<Body> {
    if ok {
        json(200, &b.snapshot())
    } else {
        json(500, &serde_json::json!({ "error": "Couldn't save that. It works until Hashi closes, check that its settings folder can be written to." }))
    }
}

fn redirect(to: &str) -> Response<Body> {
    Response::builder().status(StatusCode::FOUND).header(header::LOCATION, to).body(Body::empty()).unwrap()
}

// `live`: the play's events the page asked for, by their names
fn stream(first: Option<String>, mut rx: broadcast::Receiver<Arc<str>>, mut live: Option<(broadcast::Receiver<Arc<str>>, Vec<&'static str>)>, b: Option<Arc<Bridge>>) -> Response<Body> {
    let body = async_stream::stream! {
        if let Some(first) = first {
            yield Ok::<Bytes, Infallible>(Bytes::from(first));
        }
        let mut ping = tokio::time::interval(Duration::from_secs(15));
        ping.tick().await;
        loop {
            tokio::select! {
                m = rx.recv() => match m {
                    Ok(text) => yield Ok(Bytes::from(text.to_string())),
                    // fell behind, a fresh snapshot covers it
                    Err(broadcast::error::RecvError::Lagged(_)) => if let Some(b) = &b {
                        yield Ok(Bytes::from(format!("data: {}\n\n", b.snapshot())));
                    },
                    Err(broadcast::error::RecvError::Closed) => break,
                },
                m = async { match live.as_mut() { Some((l, _)) => l.recv().await, None => std::future::pending().await } } => match m {
                    Ok(text) => if live.as_ref().is_some_and(|(_, names)| names.iter().any(|n| text.strip_prefix("event: ").is_some_and(|t| t.starts_with(&format!("{n}\n"))))) {
                        yield Ok(Bytes::from(text.to_string()));
                    },
                    // the next one says all of it again
                    Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(broadcast::error::RecvError::Closed) => live = None,
                },
                _ = ping.tick() => yield Ok(Bytes::from_static(b": ping\n\n")),
            }
        }
    };
    Response::builder()
        .header(header::CONTENT_TYPE, "text/event-stream")
        .header(header::CACHE_CONTROL, "no-store")
        .body(Body::from_stream(body))
        .unwrap()
}

async fn handle(State(b): State<Arc<Bridge>>, req: Request) -> Response<Body> {
    let host = req.headers().get(header::HOST).and_then(|h| h.to_str().ok()).unwrap_or("").to_string();
    let origin = req.headers().get(header::ORIGIN).and_then(|h| h.to_str().ok()).map(String::from);
    let port = b.env.port;
    // dns rebinding / random sites
    let allowed_host = host == format!("127.0.0.1:{port}") || host == format!("localhost:{port}");
    if !allowed_host || origin.as_ref().is_some_and(|o| !b.env.counter_origins.contains(o)) {
        return empty(403);
    }
    let mut res = route(&b, req, origin.is_some()).await;
    if let Some(o) = origin.and_then(|o| HeaderValue::from_str(&o).ok()) {
        res.headers_mut().insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, o);
        res.headers_mut().insert(header::VARY, HeaderValue::from_static("origin"));
    }
    res
}

// &aspect=1.6 lays the skin out for a screen that shape instead of 16:9
fn skin_aspect(req: &Request) -> Option<f64> {
    url::form_urlencoded::parse(req.uri().query().unwrap_or("").as_bytes()).find(|(k, _)| k == "aspect").and_then(|(_, v)| v.parse().ok())
}

// ?keys=7&at=<when the page loaded the skin>&edits=<json>, `at` only telling loads apart
fn skin_query(req: &Request) -> Option<(usize, String, String)> {
    let query: Vec<(String, String)> = url::form_urlencoded::parse(req.uri().query().unwrap_or("").as_bytes()).into_owned().collect();
    let get = |name: &str| query.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
    let keys = get("keys")?.parse::<usize>().ok().filter(|k| (1..=10).contains(k))?;
    Some((keys, get("at").unwrap_or_default(), get("edits").unwrap_or_default()))
}

async fn route(b: &Arc<Bridge>, req: Request, has_origin: bool) -> Response<Body> {
    let method = req.method().clone();
    let path = req.uri().path().to_string();

    if method == Method::OPTIONS {
        return Response::builder()
            .status(204)
            .header(header::ACCESS_CONTROL_ALLOW_METHODS, "GET, POST")
            .header(header::ACCESS_CONTROL_ALLOW_HEADERS, "content-type")
            .header(header::ACCESS_CONTROL_MAX_AGE, "600")
            .body(Body::empty())
            .unwrap();
    }

    if method == Method::GET {
        if path == "/" {
            return redirect(COUNTER_PATH);
        }
        if let Some(rel) = path.strip_prefix(COUNTER_PATH) {
            let rel = percent_encoding::percent_decode_str(rel).decode_utf8_lossy().into_owned();
            let query = req.uri().query().unwrap_or("");
            if rel.is_empty() && b.env.port != DEFAULT_PORT && !query.split('&').any(|p| p.starts_with("bridge=")) {
                let sep = if query.is_empty() { "" } else { "&" };
                return redirect(&format!("{COUNTER_PATH}?{query}{sep}bridge={}", b.env.port));
            }
            let rel = if rel.is_empty() { "index.html".to_string() } else { rel };
            if rel.split(['/', '\\']).any(|p| p == "..") {
                return empty(404);
            }
            return match Counter::get(&rel) {
                Some(file) => Response::builder()
                    .header(header::CONTENT_TYPE, counter_type(&rel))
                    .header(header::CACHE_CONTROL, "no-cache")
                    .body(Body::from(file.data.into_owned()))
                    .unwrap(),
                None => empty(404),
            };
        }
        if let Some(id) = path.strip_prefix("/cover/") {
            // /cover/selected?md5=: the selected map's, the md5 only keeps the browser from reusing another's
            let file = if id == "selected" {
                replays::selected_cover(b)
            } else if id == "etterna" {
                // ?chart= as with selected, the song Etterna has up
                let file = b.st().reader.etterna.as_ref().and_then(|e| e.pointer("/song/file")).and_then(Value::as_str).map(String::from);
                let Some(file) = file else { return empty(404) };
                tokio::task::spawn_blocking(move || crate::etterna::background(&crate::etterna::song_file(&crate::etterna::locate()?, &file)?)).await.ok().flatten()
            } else if let Some(local) = id.strip_prefix("local:") {
                crate::local::cover(b, local).await
            } else {
                let item = b.st().queue.items.iter().find(|i| i.id == id).cloned();
                let Some(item) = item else { return empty(404) };
                replays::cover_file(b, &item).await
            };
            let Some(file) = file else { return empty(404) };
            let Ok(bytes) = crate::read_capped(&file, crate::MAX_IMAGE_BYTES).await else { return empty(404) };
            let Some(mut kind) = replays::image_type(&file).or_else(|| replays::sniff_image(&bytes)) else { return empty(404) };
            let mut bytes = Bytes::from(bytes);
            // a play's is only ever in a list, the selected map's is also the overlay's background
            if !["selected", "etterna"].contains(&id) {
                if let Some(small) = replays::small_cover(bytes.clone()).await {
                    (bytes, kind) = (small.into(), "image/jpeg");
                }
            }
            return Response::builder()
                .header(header::CONTENT_TYPE, kind)
                .header(header::CACHE_CONTROL, "max-age=3600")
                .body(Body::from(bytes))
                .unwrap();
        }
        if let Some(md5) = path.strip_prefix("/leaderboard/") {
            if !leaderboard::valid_md5(md5) {
                return empty(404);
            }
            let query = req.uri().query().unwrap_or("");
            let (Some((speed, mods)), Some(filters)) = (leaderboard::parse_variant(query), leaderboard::parse_filters(query)) else { return empty(400) };
            let (status, body) = leaderboard::board(b, md5, speed, mods, filters).await;
            let mut res = json(status, &body);
            res.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            return res;
        }
        if let Some(id) = path.strip_prefix("/analysis/") {
            let (status, body) = analysis::for_play(b, id).await;
            let mut res = json(status, &body);
            res.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            return res;
        }
        if path == "/cut/map" {
            let (status, body) = crate::cut::map(b).await;
            let mut res = json(status, &body);
            res.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            return res;
        }
        // /cut/song/<md5>?rate=1.2
        if let Some(md5) = path.strip_prefix("/cut/song/") {
            let rate = url::form_urlencoded::parse(req.uri().query().unwrap_or("").as_bytes()).find(|(k, _)| k == "rate").and_then(|(_, v)| v.parse::<f64>().ok());
            let Some(rate) = crate::rate::checked(rate.unwrap_or(1.0)) else { return empty(400) };
            return match crate::cut::song(md5, rate).await {
                Some(bytes) => Response::builder().header(header::CONTENT_TYPE, "application/octet-stream").body(Body::from(bytes)).unwrap(),
                None => empty(404),
            };
        }
        // the selected map's, ?md5= the one the page has up
        if path == "/dan/selected" {
            let md5 = url::form_urlencoded::parse(req.uri().query().unwrap_or("").as_bytes()).find(|(k, _)| k == "md5").map(|(_, v)| v.into_owned()).unwrap_or_default();
            let (status, body) = crate::dan::selected(b, &md5).await;
            let mut res = json(status, &body);
            res.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            return res;
        }
        // the chart selected in Etterna, ?chart= the key of the one the page has up
        if path == "/dan/etterna" {
            let chart = url::form_urlencoded::parse(req.uri().query().unwrap_or("").as_bytes()).find(|(k, _)| k == "chart").map(|(_, v)| v.into_owned()).unwrap_or_default();
            let (status, body) = crate::dan::etterna(b, &chart).await;
            let mut res = json(status, &body);
            res.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            return res;
        }
        // the rate changer's map at ?rate=
        if let Some(md5) = path.strip_prefix("/dan/rate/") {
            let rate = url::form_urlencoded::parse(req.uri().query().unwrap_or("").as_bytes()).find(|(k, _)| k == "rate").and_then(|(_, v)| v.parse::<f64>().ok());
            let (status, body) = crate::dan::at_rate(b, md5, rate.unwrap_or(1.0)).await;
            let mut res = json(status, &body);
            res.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            return res;
        }
        if path == "/looks/samples" {
            return json(200, &crate::looks::samples(b).await);
        }
        if path == "/profile" {
            let mut res = json(200, &crate::profile::summary(b).await);
            res.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            return res;
        }
        if path == "/skin/chart" {
            let query: Vec<(String, String)> = url::form_urlencoded::parse(req.uri().query().unwrap_or("").as_bytes()).into_owned().collect();
            let play = query.iter().find(|(k, _)| k == "play").map(|(_, v)| v.clone());
            let etterna = query.iter().any(|(k, v)| k == "for" && v == "etterna");
            let (status, body) = crate::skin::chart(b, play.as_deref(), etterna).await;
            let mut res = json(status, &body);
            res.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            return res;
        }
        // ?keys=7, or &play=<id> for that play's own
        if path == "/skin/timing" {
            let query: Vec<(String, String)> = url::form_urlencoded::parse(req.uri().query().unwrap_or("").as_bytes()).into_owned().collect();
            let get = |name: &str| query.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
            let Some(keys) = get("keys").and_then(|k| k.parse::<usize>().ok()).filter(|k| (1..=10).contains(k)) else { return empty(400) };
            let mut res = json(200, &crate::skin::timing(b, keys, get("play").as_deref()).await);
            res.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            return res;
        }
        if path == "/skin/live" {
            let mut res = json(200, &crate::skin::live(b));
            res.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            return res;
        }
        // ?for=etterna or ?for=osu: which game the skin page edits for, until it says otherwise
        if path == "/skin" {
            match url::form_urlencoded::parse(req.uri().query().unwrap_or("").as_bytes()).find(|(k, _)| k == "for").map(|(_, v)| v.into_owned()).as_deref() {
                Some("etterna") => crate::skin::set_for_etterna(true),
                Some("osu") => crate::skin::set_for_etterna(false),
                _ => {}
            }
            let mut res = json(200, &crate::skin::info(b));
            res.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            return res;
        }
        // /skin/upload/<id>.png, an image added for a stage's side
        if let Some(id) = path.strip_prefix("/skin/upload/").and_then(|r| r.strip_suffix(".png")) {
            let id = id.to_string();
            return match tokio::task::spawn_blocking(move || crate::skin_render::upload_png(&id)).await {
                Ok(Some(bytes)) => Response::builder()
                    .header(header::CONTENT_TYPE, "image/png")
                    .header(header::CACHE_CONTROL, "max-age=86400")
                    .body(Body::from(bytes))
                    .unwrap(),
                _ => empty(404),
            };
        }
        // /skin/thumb?path=mania\note1&at=.., and /skin/rim?..&ends=0 for a body's art
        if path == "/skin/images" || path == "/skin/thumb" || path == "/skin/rim" || path == "/skin/art" || path == "/skin/split" {
            let query: Vec<(String, String)> = url::form_urlencoded::parse(req.uri().query().unwrap_or("").as_bytes()).into_owned().collect();
            let get = |name: &str| query.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone()).unwrap_or_default();
            let Ok(found) = crate::skin::current(b) else { return empty(404) };
            let (at, reference) = (get("at"), get("path"));
            if path == "/skin/rim" {
                let ends = get("ends") != "0";
                return match tokio::task::spawn_blocking(move || crate::skin_render::rim(&found.dir, &at, &reference, ends)).await {
                    Ok(v) => json(200, &v),
                    Err(_) => empty(500),
                };
            }
            if path == "/skin/split" {
                return match tokio::task::spawn_blocking(move || crate::skin_render::split(&found.dir, &at, &reference)).await {
                    Ok(Some(v)) => json(200, &v),
                    _ => empty(404),
                };
            }
            if path == "/skin/images" {
                return match tokio::task::spawn_blocking(move || crate::skin_render::images(&found.dir, &at)).await {
                    Ok(Ok(v)) => json(200, &v),
                    Ok(Err(e)) => json(422, &serde_json::json!({ "error": e })),
                    Err(_) => empty(500),
                };
            }
            let full = path == "/skin/art";
            return match tokio::task::spawn_blocking(move || if full { crate::skin_render::art(&found.dir, &at, &reference) } else { crate::skin_render::thumb(&found.dir, &at, &reference) }).await {
                Ok(Some(bytes)) => Response::builder()
                    .header(header::CONTENT_TYPE, "image/png")
                    .header(header::CACHE_CONTROL, "max-age=3600")
                    .body(Body::from(bytes))
                    .unwrap(),
                _ => empty(404),
            };
        }
        if path == "/skin/scene" {
            let (Some((keys, at, edits)), Ok(found)) = (skin_query(&req), crate::skin::current(b)) else { return empty(404) };
            let aspect = skin_aspect(&req);
            let lazer = found.client == "lazer";
            return match tokio::task::spawn_blocking(move || crate::skin_render::scene(&found.dir, keys, &at, &edits, aspect, lazer)).await {
                Ok(Ok(scene)) => {
                    let mut res = json(200, &scene);
                    res.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
                    res
                }
                Ok(Err(e)) => json(422, &serde_json::json!({ "error": e })),
                Err(_) => empty(500),
            };
        }
        // /skin/sprite/<id>.png?keys=7&at=.., the same query as the scene it belongs to
        if let Some(id) = path.strip_prefix("/skin/sprite/").and_then(|r| r.strip_suffix(".png")) {
            let (Ok(id), Some((keys, at, edits)), Ok(found)) = (id.parse::<usize>(), skin_query(&req), crate::skin::current(b)) else { return empty(404) };
            let aspect = skin_aspect(&req);
            let lazer = found.client == "lazer";
            return match tokio::task::spawn_blocking(move || crate::skin_render::sprite(&found.dir, keys, &at, &edits, aspect, lazer, id)).await {
                Ok(Ok(Some(bytes))) => Response::builder()
                    .header(header::CONTENT_TYPE, "image/png")
                    .header(header::CACHE_CONTROL, "max-age=3600")
                    .body(Body::from(bytes))
                    .unwrap(),
                Ok(Ok(None)) => empty(404),
                Ok(Err(e)) => json(422, &serde_json::json!({ "error": e })),
                Err(_) => empty(500),
            };
        }
        // what Hashi has applied to the skin, by keymode, for the page to start from
        if path == "/skin/applied" {
            let Ok(found) = crate::skin::current(b) else { return empty(404) };
            let applied = if crate::skin::for_etterna() { crate::etterna::app::applied(b) } else { crate::skin_render::applied(&found.dir) };
            let mut res = json(200, &applied);
            res.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            return res;
        }
        if path == "/skin.png" {
            let (Some((keys, at, edits)), Ok(found)) = (skin_query(&req), crate::skin::current(b)) else { return empty(404) };
            let lazer = found.client == "lazer";
            let draw = move || match edits.is_empty() {
                true => crate::skin_render::render(&found.dir, keys, lazer),
                false => crate::skin_render::render_edited(&found.dir, keys, &at, &edits, lazer),
            };
            return match tokio::task::spawn_blocking(draw).await {
                Ok(Ok(bytes)) => Response::builder()
                    .header(header::CONTENT_TYPE, "image/png")
                    // the page asks again with a new ?at= to see changes, redraws reuse this one
                    .header(header::CACHE_CONTROL, "max-age=3600")
                    .body(Body::from(bytes))
                    .unwrap(),
                Ok(Err(e)) => json(422, &serde_json::json!({ "error": e })),
                Err(_) => empty(500),
            };
        }
        // what the local plays are up to, ?since=<n> the results after the first n, ?plays=1 the plays too
        if path == "/local" {
            let query: Vec<(String, String)> = url::form_urlencoded::parse(req.uri().query().unwrap_or("").as_bytes()).into_owned().collect();
            let since = query.iter().find(|(k, _)| k == "since").and_then(|(_, v)| v.parse().ok()).unwrap_or(0);
            return json(200, &crate::local::status(b, since, query.iter().any(|(k, _)| k == "plays")));
        }
        if path == "/local/games" {
            return json(200, &crate::local::games(b));
        }
        if path == "/state" {
            let mut res = json(200, &b.snapshot());
            res.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            return res;
        }
        if path == "/etterna" {
            let b = b.clone();
            let Ok(v) = tokio::task::spawn_blocking(move || crate::etterna::app::info(&b)).await else { return empty(500) };
            let mut res = json(200, &v);
            res.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            return res;
        }
        if path == "/events" {
            let first = format!("retry: 2000\ndata: {}\n\n", b.snapshot());
            // ?live=1: the page shows a play's accuracy as it goes, ?clock=1 where its song is
            let asked = |p: &str| req.uri().query().is_some_and(|q| q.split('&').any(|x| x == p));
            let names: Vec<&'static str> = [("live=1", "live"), ("clock=1", "clock")].into_iter().filter(|(p, _)| asked(p)).map(|(_, n)| n).collect();
            let live = (!names.is_empty()).then(|| (b.live_events.subscribe(), names));
            return stream(Some(first), b.events.subscribe(), live, Some(b.clone()));
        }
        return empty(404);
    }

    // POSTs need the counter's origin
    if method == Method::POST && has_origin {
        if path == "/window/skin" {
            let Some(line) = crate::skin::window_line(b) else { return empty(404) };
            b.window_action(&line);
            return empty(204);
        }
        // /skin/player?state=<json>: the game size window saying it's open, where it is in the map
        // or that it was clicked to pause, for the skin page to follow
        if path == "/skin/player" {
            let state = url::form_urlencoded::parse(req.uri().query().unwrap_or("").as_bytes()).find(|(k, _)| k == "state").map(|(_, v)| v.into_owned());
            return empty(if state.is_some_and(|s| crate::skin::player_status(b, &s)) { 204 } else { 400 });
        }
        // /skin/live?state=<json>
        if path == "/skin/live" {
            let state = url::form_urlencoded::parse(req.uri().query().unwrap_or("").as_bytes()).find(|(k, _)| k == "state").map(|(_, v)| v.into_owned());
            return empty(if state.is_some_and(|s| crate::skin::set_live(b, &s)) { 204 } else { 400 });
        }
        // overlay/on|off, overlay-through/on|off (clicks go to the game), overlay-blur/on|off,
        // overlay-size/<w>x<h>x<zoom percent>, the window in css px and the card's zoom in it,
        // overlay-ease/<w>x<h>, a size for a while that isn't kept
        if let Some((what, value)) = path.strip_prefix("/window/").and_then(|p| p.split_once('/')).filter(|(w, _)| w.starts_with("overlay")) {
            let px = |n: &str, max: u16| n.parse::<u16>().ok().filter(|n| (1..=max).contains(n));
            let ok = match what {
                "overlay" | "overlay-through" | "overlay-blur" => matches!(value, "on" | "off"),
                "overlay-ease" => value.split_once('x').is_some_and(|(w, h)| px(w, 4000).is_some() && px(h, 4000).is_some()),
                "overlay-size" => {
                    let mut n = value.split('x');
                    matches!((n.next(), n.next(), n.next(), n.next()), (Some(w), Some(h), Some(z), None)
                        if px(w, 4000).is_some() && px(h, 4000).is_some() && px(z, 400).is_some_and(|z| z >= 50))
                }
                _ => false,
            };
            if !ok {
                return empty(400);
            }
            b.window_action(&format!("{what} {}", value.replace('x', " ")));
            return empty(204);
        }
        if let Some(name) = path.strip_prefix("/window/") {
            if !WINDOW_ACTIONS.contains(&name) {
                return empty(404);
            }
            b.window_action(name);
            return empty(204);
        }
        if path == "/live/on" || path == "/live/off" {
            let ok = crate::live::set_live_setting(b, path == "/live/on").await;
            return saved(b, ok);
        }
        if path == "/local/scan" {
            return match crate::local::scan(b).await {
                Ok(found) => json(200, &found),
                Err(message) => {
                    crate::log!("local plays: {message}");
                    json(500, &serde_json::json!({ "error": message }))
                }
            };
        }
        // the ids of the plays to send
        if path == "/local/send" {
            let Ok(bytes) = axum::body::to_bytes(req.into_body(), 32 << 20).await else { return empty(413) };
            let Ok(ids) = serde_json::from_slice::<Vec<String>>(&bytes) else { return empty(400) };
            return empty(if crate::local::send(b, ids) { 204 } else { 409 });
        }
        if let Some(what) = path.strip_prefix("/local/") {
            return empty(if crate::local::steer(b, what) { 204 } else { 404 });
        }
        if path == "/looks/mine" {
            crate::looks::refresh_mine(b, false);
            return empty(204);
        }
        if path == "/presence/on" || path == "/presence/off" {
            let ok = presence::set_presence_setting(b, path == "/presence/on").await;
            return saved(b, ok);
        }
        // /theme/<hue>/<saturation>
        if let Some(rest) = path.strip_prefix("/theme/") {
            let parsed = rest.split_once('/').and_then(|(h, v)| Some((h.parse::<u16>().ok()?, v.parse::<u8>().ok()?)));
            let Some((hue, sat)) = parsed.filter(|(h, v)| *h < 360 && *v <= 100) else { return empty(400) };
            let ok = b.set_theme(hue, sat).await;
            return saved(b, ok);
        }
        // /sharing/both, /sharing/plays, /sharing/live, /sharing/none
        if let Some(choice) = path.strip_prefix("/sharing/") {
            let Some((plays, live)) = (match choice {
                "both" => Some((true, true)),
                "plays" => Some((true, false)),
                "live" => Some((false, true)),
                "none" => Some((false, false)),
                _ => None,
            }) else {
                return empty(404);
            };
            let plays_saved = b.set_send_plays(plays).await;
            let live_saved = presence::set_presence_setting(b, live).await;
            return saved(b, plays_saved && live_saved);
        }
        // the image file itself as the body
        if path == "/skin/upload" {
            let Ok(bytes) = axum::body::to_bytes(req.into_body(), crate::MAX_IMAGE_BYTES as usize).await else { return empty(413) };
            return match tokio::task::spawn_blocking(move || crate::skin_render::save_upload(&bytes)).await {
                Ok(Ok(v)) => json(200, &v),
                Ok(Err(e)) => json(422, &serde_json::json!({ "error": e })),
                Err(_) => empty(500),
            };
        }
        // /skin/join?at=.., the pictures as JSON in the body
        if path == "/skin/join" {
            let Ok(found) = crate::skin::current(b) else { return empty(404) };
            let at = url::form_urlencoded::parse(req.uri().query().unwrap_or("").as_bytes()).find(|(k, _)| k == "at").map(|(_, v)| v.into_owned()).unwrap_or_default();
            let Ok(body) = axum::body::to_bytes(req.into_body(), 1 << 20).await else { return empty(413) };
            return match tokio::task::spawn_blocking(move || crate::skin_render::join(&found.dir, &at, &body)).await {
                Ok(Ok(v)) => json(200, &v),
                Ok(Err(e)) => json(422, &serde_json::json!({ "error": e })),
                Err(_) => empty(500),
            };
        }
        if path == "/skin/paste" {
            return match tokio::task::spawn_blocking(crate::skin_render::paste_upload).await {
                Ok(Ok(v)) => json(200, &v),
                Ok(Err(e)) => json(422, &serde_json::json!({ "error": e })),
                Err(_) => empty(500),
            };
        }
        // /skin/apply-new?keys=7&edits=<json>&name=..
        if path == "/skin/apply-new" {
            let (Ok(found), Some((keys, _, edits))) = (crate::skin::current(b), skin_query(&req)) else { return empty(404) };
            if !found.stored {
                return empty(404);
            }
            let name = url::form_urlencoded::parse(req.uri().query().unwrap_or("").as_bytes()).find(|(k, _)| k == "name").map(|(_, v)| v.into_owned()).unwrap_or_default();
            let b = b.clone();
            return match tokio::task::spawn_blocking(move || crate::skin::apply_as_new(&b, &found, keys, &edits, &name)).await {
                Ok(Ok(v)) => json(200, &v),
                Ok(Err(e)) => json(422, &serde_json::json!({ "error": e })),
                Err(_) => empty(500),
            };
        }
        if path == "/skin/fix" {
            let Ok(found) = crate::skin::current(b) else { return empty(404) };
            if found.client != "lazer" || crate::skin::for_etterna() {
                return empty(404);
            }
            let b2 = b.clone();
            let work = move || match found.stored {
                true => crate::lazer::save(&b2, &found, |dir| crate::skin_render::fix_tiffs(dir).map(|n| serde_json::json!(n))).map(|v| v.as_u64().unwrap_or(0) as usize),
                false => crate::skin_render::fix_tiffs(&found.dir),
            };
            return match tokio::task::spawn_blocking(work).await {
                Ok(Ok(n)) => json(200, &serde_json::json!({ "fixed": n })),
                Ok(Err(e)) => json(422, &serde_json::json!({ "error": e })),
                Err(_) => empty(500),
            };
        }
        // /etterna/apply?skin=lazer:<id>&speed=31
        if path == "/etterna/apply" {
            let query: Vec<(String, String)> = url::form_urlencoded::parse(req.uri().query().unwrap_or("").as_bytes()).into_owned().collect();
            let get = |name: &str| query.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
            let (Some(skin), Some(speed)) = (get("skin"), get("speed").and_then(|v| v.parse::<f64>().ok())) else { return empty(400) };
            let b = b.clone();
            let choice = crate::etterna::app::Choice { skin, speed, edits: Default::default() };
            return match tokio::task::spawn_blocking(move || crate::etterna::app::pick(&b, choice)).await {
                Ok(Ok(v)) => json(200, &v),
                Ok(Err(e)) => json(422, &serde_json::json!({ "error": e })),
                Err(_) => empty(500),
            };
        }
        // /skin/apply?keys=7&edits=<json>&state=<the page's own json>, /skin/undo
        if path == "/skin/apply" || path == "/skin/undo" {
            // for Etterna the edits go into its noteskin, never the osu! skin
            if crate::skin::for_etterna() {
                let query = skin_query(&req);
                let state = url::form_urlencoded::parse(req.uri().query().unwrap_or("").as_bytes()).find(|(k, _)| k == "state").map(|(_, v)| v.into_owned());
                let undo = path == "/skin/undo";
                if !undo && query.is_none() {
                    return json(422, &serde_json::json!({ "error": "No keymode given." }));
                }
                let b2 = b.clone();
                let work = move || crate::etterna::app::apply_edits(&b2, query.filter(|_| !undo).map(|(keys, _, edits)| (keys, edits, state)));
                return match tokio::task::spawn_blocking(work).await {
                    Ok(Ok(v)) => json(200, &v),
                    Ok(Err(e)) => json(422, &serde_json::json!({ "error": e })),
                    Err(_) => empty(500),
                };
            }
            let Ok(found) = crate::skin::current(b) else { return empty(404) };
            let query = skin_query(&req);
            let state = url::form_urlencoded::parse(req.uri().query().unwrap_or("").as_bytes()).find(|(k, _)| k == "state").map(|(_, v)| v.into_owned());
            let undo = path == "/skin/undo";
            let lazer = found.client == "lazer";
            let change = move |dir: &std::path::Path| match (undo, query) {
                (true, _) => crate::skin_render::undo(dir).map(|()| serde_json::json!({})),
                (false, Some((keys, _, edits))) => crate::skin_render::apply(dir, keys, &edits, state.as_deref()).and_then(|v| {
                    // lazer can't read TIFFs
                    if lazer {
                        crate::skin_render::fix_tiffs(dir)?;
                    }
                    Ok(v)
                }),
                (false, None) => Err("No keymode given.".into()),
            };
            let b2 = b.clone();
            // a lazer skin Hashi read out of lazer's database is saved back into it
            let work = move || if found.stored { crate::lazer::save(&b2, &found, change) } else { change(&found.dir) };
            return match tokio::task::spawn_blocking(work).await {
                Ok(Ok(v)) => json(200, &v),
                Ok(Err(e)) => json(422, &serde_json::json!({ "error": e })),
                Err(_) => empty(500),
            };
        }
        // POST so only the counter can read it, the log has the player's paths in it
        if path == "/report/log" {
            let b2 = b.clone();
            let preview = tokio::task::spawn_blocking(move || crate::report::log_preview(&b2)).await.unwrap_or(Value::Null);
            return json(200, &preview);
        }
        // { "text": "...", "log": true }
        if path == "/report" {
            let Ok(bytes) = axum::body::to_bytes(req.into_body(), 64 * 1024).await else { return empty(413) };
            let Ok(ask) = serde_json::from_slice::<Value>(&bytes) else { return empty(400) };
            let text = ask.get("text").and_then(Value::as_str).unwrap_or_default();
            let with_log = ask.get("log").and_then(Value::as_bool).unwrap_or(true);
            return match crate::report::send(b, text, with_log).await {
                Ok(sent) => json(200, &sent),
                Err(message) => json(400, &serde_json::json!({ "error": message })),
            };
        }
        // /practice/<play id>?from=58&to=66&repeats=4&slowest=0.85&lead=2&goal=96.9
        if let Some(id) = path.strip_prefix("/practice/") {
            let Some(options) = practice::Options::from_query(req.uri().query().unwrap_or("")) else { return empty(400) };
            let (status, body) = practice::make(b, id, options).await;
            return json(status, &body);
        }
        // /cut/<md5>?from=61200&to=92400&name=..., in the map's own ms, and the changes /rate takes
        if let Some(md5) = path.strip_prefix("/cut/") {
            let q: Vec<(String, String)> = url::form_urlencoded::parse(req.uri().query().unwrap_or("").as_bytes()).into_owned().collect();
            let text = |k: &str| q.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
            let num = |k: &str| text(k).and_then(|v| v.parse::<f64>().ok());
            let (Some(from), Some(to), Some(changes)) = (num("from"), num("to"), changes(&q)) else { return empty(400) };
            let (status, body) = crate::cut::make(b, md5, from, to, text("name"), changes).await;
            return json(status, &body);
        }
        // /rate/<md5>?rate=1.25&pitch=keep&fln=snap:4&od=8&hp=7&name=..., the whole map into its own set
        if let Some(md5) = path.strip_prefix("/rate/") {
            let q: Vec<(String, String)> = url::form_urlencoded::parse(req.uri().query().unwrap_or("").as_bytes()).into_owned().collect();
            let Some(changes) = changes(&q) else { return empty(400) };
            let name = q.iter().find(|(n, _)| n == "name").map(|(_, v)| v.clone());
            let (status, body) = crate::rate::make(md5, changes, name).await;
            return json(status, &body);
        }
        // /goals/<id>/target/<percent>
        if let Some((goal, value)) = path.strip_prefix("/goals/").and_then(|r| r.split_once("/target/")) {
            let Some(target) = value.parse::<f64>().ok().filter(|t| (1.0..=100.0).contains(t)) else { return empty(400) };
            return if crate::goals::set_target(b, goal, target).await { json(200, &b.snapshot()) } else { empty(404) };
        }
        if let Some(goal) = path.strip_prefix("/goals/").and_then(|r| r.strip_suffix("/dismiss")) {
            return if crate::goals::dismiss(b, goal).await { json(200, &b.snapshot()) } else { empty(404) };
        }
        // /finger/4/0/ring
        if let Some(rest) = path.strip_prefix("/finger/") {
            let parts: Vec<&str> = rest.split('/').collect();
            let [keys, column, finger] = parts[..] else { return empty(404) };
            let (Ok(keys), Ok(column)) = (keys.parse::<usize>(), column.parse::<usize>()) else { return empty(400) };
            if !(1..=18).contains(&keys) || column >= keys || !analysis::FINGERS.contains(&finger) {
                return empty(400);
            }
            let ok = b.set_finger(keys, column, finger).await;
            return saved(b, ok);
        }
        if path == "/guide/read" {
            let ok = b.read_guide().await;
            return saved(b, ok);
        }
        if path == "/analysis/on" || path == "/analysis/off" {
            let ok = b.set_analysis(path == "/analysis/on").await;
            return saved(b, ok);
        }
        if path == "/skip-connect/on" || path == "/skip-connect/off" {
            let ok = b.set_skip_connect(path == "/skip-connect/on").await;
            return saved(b, ok);
        }
        if path == "/show-dans/on" || path == "/show-dans/off" {
            let ok = b.set_show_dans(path == "/show-dans/on").await;
            return saved(b, ok);
        }
        if path == "/start-in-tray/on" || path == "/start-in-tray/off" {
            let ok = b.set_start_in_tray(path == "/start-in-tray/on").await;
            return saved(b, ok);
        }
        if path == "/thumb/left" || path == "/thumb/right" {
            let ok = b.set_thumb(path == "/thumb/right").await;
            return saved(b, ok);
        }
        // /ui-scale-live/125: the window zoomed while the slider's dragged, kept once it's let go
        if let Some(p) = path.strip_prefix("/ui-scale-live/") {
            let Some(percent) = p.parse::<u16>().ok().filter(|p| crate::UI_SCALE.contains(p)) else { return empty(400) };
            b.window_action(&format!("zoom {percent}"));
            return empty(204);
        }
        // /ui-scale/125, in percent
        if let Some(p) = path.strip_prefix("/ui-scale/") {
            let Some(percent) = p.parse::<u16>().ok().filter(|p| crate::UI_SCALE.contains(p)) else { return empty(400) };
            let ok = b.set_ui_scale(percent).await;
            return saved(b, ok);
        }
        if path == "/songs-dir/pick" {
            let from = b.songs_dir();
            let picked = tokio::task::spawn_blocking(move || {
                let dialog = rfd::FileDialog::new().set_title("Your osu! Songs folder");
                if from.is_dir() { dialog.set_directory(from) } else { dialog }.pick_folder()
            })
            .await
            .ok()
            .flatten();
            return match picked {
                Some(dir) => {
                    let ok = b.set_songs_dir(Some(dir)).await;
                    saved(b, ok)
                }
                None => json(200, &b.snapshot()),
            };
        }
        if path == "/songs-dir/reset" {
            let ok = b.set_songs_dir(None).await;
            return saved(b, ok);
        }
        if path == "/on-top/on" || path == "/on-top/off" {
            let ok = b.set_on_top(path == "/on-top/on").await;
            return saved(b, ok);
        }
        if path == "/update/download" {
            update::open_download_page(b);
            return json(200, &b.snapshot());
        }
        if path == "/autostart/on" || path == "/autostart/off" {
            return match autostart::set(b, path == "/autostart/on").await {
                Ok(()) => json(200, &b.snapshot()),
                Err(e) => json(500, &serde_json::json!({ "error": format!("Couldn't change that: {e}") })),
            };
        }
        // /plays/<id>/hold, /plays/<id>/send
        if let Some((id, what)) = path.strip_prefix("/plays/").and_then(|r| r.rsplit_once('/')).filter(|(_, w)| ["hold", "send"].contains(w)) {
            let done = queue::hold(b, id, what == "hold") || (what == "send" && queue::send_kept(b, id));
            return if done { json(200, &b.snapshot()) } else { empty(404) };
        }
        // /plays/<id>/remove
        if let Some(id) = path.strip_prefix("/plays/").and_then(|r| r.strip_suffix("/remove")) {
            return if queue::remove(b, id) { json(200, &b.snapshot()) } else { empty(404) };
        }
        if path == "/update/install" {
            update::install(b);
            return json(200, &b.snapshot());
        }
        if path == "/update/check" {
            return match update::check(b, true).await {
                Ok(()) => json(200, &b.snapshot()),
                Err(e) => {
                    log!("update check: {e}");
                    empty(502)
                }
            };
        }
        if path == "/update/later" {
            update::dismiss(b);
            return json(200, &b.snapshot());
        }
        if ["/connect", "/cancel", "/disconnect"].contains(&path.as_str()) {
            let result = match path.as_str() {
                "/connect" => auth::start_connect(b).await,
                "/cancel" => {
                    let attempt = b.st().connect_attempt.clone();
                    if let Some(a) = attempt {
                        a.cancel();
                    }
                    Ok(())
                }
                _ => {
                    auth::disconnect(b).await;
                    Ok(())
                }
            };
            return match result {
                Ok(()) => json(200, &b.snapshot()),
                Err(e) => {
                    log!("{path}: {e}");
                    let status = {
                        let s = b.st();
                        let has_token = s.config.connection.as_ref().is_some_and(|c| c.refresh_token.is_some());
                        if has_token { s.connection.status.clone() } else { "offline".into() }
                    };
                    auth::set_connection(b, &status, Some(e.message().into()));
                    json(502, &serde_json::json!({ "error": e.message() }))
                }
            };
        }
    }
    empty(404)
}

pub(crate) fn serve(b: &Arc<Bridge>, listener: tokio::net::TcpListener) {
    let app = Router::new().fallback(handle).with_state(b.clone());
    log!("counter API on http://127.0.0.1:{}", b.env.port);
    b.spawn(async move {
        if let Err(e) = axum::serve(listener, app).await {
            log!("counter server stopped: {e}");
        }
    });
}

pub(crate) fn serve_callback(b: &Arc<Bridge>, listener: tokio::net::TcpListener, callback_path: &'static str, state: String, attempt: Arc<Attempt>, stop: oneshot::Receiver<()>) {
    let port = b.env.port;
    let app = Router::new().fallback(move |req: Request| {
        let state = state.clone();
        let attempt = attempt.clone();
        async move {
            if req.uri().path() != callback_path {
                return empty(404);
            }
            let q: std::collections::HashMap<String, String> =
                url::form_urlencoded::parse(req.uri().query().unwrap_or("").as_bytes()).into_owned().collect();
            if q.get("state") != Some(&state) {
                return Response::builder()
                    .status(400)
                    .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
                    .body(Body::from("This does not match the current connection attempt."))
                    .unwrap();
            }
            let error = q.get("error").cloned();
            let ok = error.is_none();
            auth::settle_callback(&attempt, error, q.get("code").cloned());
            redirect(&auth::done_url(port, ok))
        }
    });
    b.spawn(async move {
        let _ = axum::serve(listener, app)
            .with_graceful_shutdown(async move {
                let _ = stop.await;
            })
            .await;
    });
}

pub(crate) fn watch_counter(b: &Arc<Bridge>) {
    if !cfg!(debug_assertions) {
        return;
    }
    use notify::Watcher;
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("counter");
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<()>();
    let Ok(mut watcher) = notify::recommended_watcher(move |e: notify::Result<notify::Event>| {
        // inotify also reports every read, serving a file would reload the window forever
        if e.is_ok_and(|e| e.kind.is_create() || e.kind.is_modify() || e.kind.is_remove()) {
            let _ = tx.send(());
        }
    }) else {
        return;
    };
    if watcher.watch(&dir, notify::RecursiveMode::Recursive).is_err() {
        return;
    }
    let b2 = b.clone();
    b.spawn(async move {
        let _keep = watcher;
        while rx.recv().await.is_some() {
            tokio::time::sleep(Duration::from_millis(150)).await;
            while rx.try_recv().is_ok() {}
            let _ = b2.events.send(Arc::from("event: reload\ndata: {}\n\n"));
        }
    });
}

// rate=1.25&pitch=keep&fln=snap:4&od=8&hp=7: pitch=keep is DT or HT, anything else NC or DC; fln is
// snap:<1/n of a beat> or ms:<ms>; fln, od and hp left out keep the map's. None for anything else
fn changes(q: &[(String, String)]) -> Option<crate::rate::Changes> {
    let text = |k: &str| q.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
    let rate = match text("rate") {
        Some(v) => v.parse::<f64>().ok().filter(|r| r.is_finite())?,
        None => 1.0,
    };
    let full_ln = match text("fln") {
        Some(g) => Some(crate::rate::Gap::parse(g)?),
        None => None,
    };
    let stat = |k: &str| match text(k) {
        Some(v) => v.parse::<f64>().ok().and_then(crate::rate::stat).map(Some),
        None => Some(None),
    };
    Some(crate::rate::Changes { rate, keep_pitch: text("pitch") == Some("keep"), full_ln, od: stat("od")?, hp: stat("hp")? })
}
