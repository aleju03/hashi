use std::sync::Arc;
use std::time::Duration;

use futures_util::future::BoxFuture;
use reqwest::header::CACHE_CONTROL;
use serde_json::{json, Value};

use crate::{log, Bridge, VERSION};

pub type Progress = Box<dyn Fn(u64, Option<u64>) + Send + Sync>;

pub trait Updater: Send + Sync {
    // whether this copy can replace itself (an installed one, not a dev build)
    fn can_install(&self) -> bool;
    // on windows the installer takes over and this never returns
    fn install(&self, url: String, progress: Progress) -> BoxFuture<'static, Result<(), String>>;
}

pub const LATEST_FILE: &str = "/hashi/latest.json";
const DOWNLOAD_PAGE: &str = "/hashi";
const RELEASES: &str = "https://github.com/aleju03/hashi/releases/tag";
const MAX_CHANGES: usize = 40;
const MAX_CHANGE_CHARS: usize = 240;
const FIRST_CHECK: Duration = Duration::from_secs(10);
const EVERY: Duration = Duration::from_secs(6 * 60 * 60);
const MAX_BYTES: usize = 64 * 1024;

type Version = (u32, u32, u32);

#[derive(Default)]
pub(crate) struct UpdateState {
    pub available: Option<String>,
    // what it changes, to read before taking it
    pub changes: Vec<Value>,
    // "later" hides it until the next start, or a newer one than that
    pub dismissed: bool,
    // installing: "downloading", "installing" or "failed"
    pub step: Option<&'static str>,
    pub done: u64,
    pub total: Option<u64>,
    pub error: Option<String>,
}

impl UpdateState {
    pub fn public(&self, can_install: bool) -> Value {
        let Some(v) = &self.available else { return Value::Null };
        let percent = self.total.filter(|t| *t > 0).map(|t| (self.done * 100 / t).min(100));
        json!({
            "version": v,
            "changes": self.changes,
            "page": format!("{RELEASES}/v{v}"),
            "dismissed": self.dismissed,
            "install": can_install,
            "step": self.step,
            "percent": percent,
            "error": self.error,
        })
    }
}

fn parse(v: &str) -> Option<Version> {
    let mut parts = v.strip_prefix('v').unwrap_or(v).split('.');
    let mut num = || parts.next().filter(|p| !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit()))?.parse().ok();
    let version = (num()?, num()?, num()?);
    parts.next().is_none().then_some(version)
}

// the release's notes as its workflow writes them from the changelog: "### Fixed" over one "- line" each
fn changes(notes: &str) -> Vec<Value> {
    let mut kind = None;
    let mut found = vec![];
    for line in notes.lines().map(str::trim) {
        if let Some(heading) = line.strip_prefix('#') {
            let heading = heading.trim_start_matches('#').trim().to_ascii_lowercase();
            kind = ["new", "fixed", "changed"].into_iter().find(|k| *k == heading);
        } else if let (Some(kind), Some(text)) = (kind, line.strip_prefix("- ").map(str::trim).filter(|t| !t.is_empty())) {
            let text: String = text.chars().take(MAX_CHANGE_CHARS).collect();
            found.push(json!({ "kind": kind, "text": text }));
        }
    }
    found.truncate(MAX_CHANGES);
    found
}

async fn latest(b: &Arc<Bridge>) -> Result<(Version, Vec<Value>), String> {
    let url = format!("{}{LATEST_FILE}", b.env.origin);
    let mut res = b
        .client()
        .get(&url)
        .header(CACHE_CONTROL, "no-cache")
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !res.status().is_success() {
        return Err(format!("HTTP {}", res.status().as_u16()));
    }
    let mut body = Vec::new();
    while let Some(chunk) = res.chunk().await.map_err(|e| e.to_string())? {
        body.extend_from_slice(&chunk);
        if body.len() > MAX_BYTES {
            return Err("the file is too big".into());
        }
    }
    let v: Value = serde_json::from_slice(&body).map_err(|e| e.to_string())?;
    let version = v.get("version").and_then(Value::as_str).and_then(parse).ok_or("no version in it")?;
    Ok((version, v.get("notes").and_then(Value::as_str).map(changes).unwrap_or_default()))
}

// 1.2.3-beta counts as 1.2.3
fn current() -> Option<Version> {
    VERSION.split(['-', '+']).next().and_then(parse)
}

// asked: by the player, so one they put off shows again
pub(crate) async fn check(b: &Arc<Bridge>, asked: bool) -> Result<(), String> {
    let current = current().ok_or("this copy has no version")?;
    let (v, changes) = latest(b).await?;
    let newer = (v > current).then(|| format!("{}.{}.{}", v.0, v.1, v.2));
    {
        let mut s = b.st();
        if s.update.available != newer {
            s.update.available = newer.clone();
            s.update.changes = changes;
        } else if !(asked && s.update.dismissed) {
            return Ok(());
        }
        s.update.dismissed = false;
    }
    if let Some(v) = newer {
        log!("update: Hashi {v} is out");
    }
    b.broadcast();
    Ok(())
}

pub(crate) fn watch_updates(b: &Arc<Bridge>) {
    if current().is_none() || !b.env.update_check {
        return;
    }
    let b2 = b.clone();
    b.spawn(async move {
        tokio::time::sleep(FIRST_CHECK).await;
        loop {
            if let Err(e) = check(&b2, false).await {
                log!("update check: {e}");
            }
            tokio::time::sleep(EVERY).await;
        }
    });
}

pub(crate) fn can_install(b: &Bridge) -> bool {
    b.opts.updater.as_ref().is_some_and(|u| u.can_install())
}

pub(crate) fn install(b: &Arc<Bridge>) {
    let Some(updater) = b.opts.updater.clone().filter(|u| u.can_install()) else { return };
    {
        let mut s = b.st();
        if s.update.available.is_none() || matches!(s.update.step, Some("downloading" | "installing")) {
            return;
        }
        s.update.step = Some("downloading");
        s.update.done = 0;
        s.update.total = None;
        s.update.error = None;
    }
    b.broadcast();
    let url = format!("{}{LATEST_FILE}", b.env.origin);
    let b2 = b.clone();
    let progress: Progress = Box::new(move |done, total| {
        {
            let mut s = b2.st();
            s.update.done = done;
            s.update.total = total;
            if total.is_some_and(|t| done >= t) {
                s.update.step = Some("installing");
            }
        }
        b2.broadcast();
    });
    let b2 = b.clone();
    b.spawn(async move {
        log!("update: installing");
        let result = updater.install(url, progress).await;
        let mut s = b2.st();
        match result {
            Ok(()) => s.update.step = Some("installing"),
            Err(e) => {
                log!("update failed: {e}");
                s.update.step = Some("failed");
                s.update.error = Some(e);
            }
        }
        drop(s);
        b2.broadcast();
    });
}

pub(crate) fn open_download_page(b: &Bridge) {
    b.open_browser(&format!("{}{DOWNLOAD_PAGE}", b.env.origin));
}

pub(crate) fn dismiss(b: &Arc<Bridge>) {
    b.st().update.dismissed = true;
    b.broadcast();
}

#[cfg(test)]
mod tests {
    use super::parse;
    use serde_json::json;

    #[test]
    fn release_notes() {
        let notes = "### New\n- Added a thing\n\n### Fixed\n-  Plays stuck  \n- \n* not a line\nNor this\n## Other\n- dropped\n#changed\n- Moved it\n";
        assert_eq!(
            super::changes(notes),
            [json!({ "kind": "new", "text": "Added a thing" }), json!({ "kind": "fixed", "text": "Plays stuck" }), json!({ "kind": "changed", "text": "Moved it" })]
        );
        assert!(super::changes("See the assets below to download and install this version.").is_empty());
        assert!(super::changes("- no heading over it").is_empty());
        let long = format!("# New\n- {}\n{}", "é".repeat(500), "- x\n".repeat(100));
        let found = super::changes(&long);
        assert_eq!(found.len(), super::MAX_CHANGES);
        assert_eq!(found[0]["text"].as_str().unwrap().chars().count(), super::MAX_CHANGE_CHARS);
    }

    #[tokio::test]
    async fn asked_for_a_check() {
        use axum::{extract::State, http::StatusCode, routing::get, Router};
        use std::sync::{Arc, Mutex};
        let file = Arc::new(Mutex::new(Some(super::VERSION.to_string())));
        let app = Router::new()
            .route(super::LATEST_FILE, get(|State(f): State<Arc<Mutex<Option<String>>>>| async move {
                match &*f.lock().unwrap() {
                    Some(v) => (StatusCode::OK, json!({ "version": v, "notes": "### New\n- A thing" }).to_string()),
                    None => (StatusCode::BAD_GATEWAY, String::new()),
                }
            }))
            .with_state(file.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let (b, dir) = crate::auth::tests::test_bridge(&origin);

        super::check(&b, true).await.unwrap();
        assert_eq!(b.st().update.available, None);

        *file.lock().unwrap() = Some("999.0.0".into());
        super::check(&b, true).await.unwrap();
        assert_eq!(b.st().update.available.as_deref(), Some("999.0.0"));
        assert_eq!(b.st().update.changes.len(), 1);

        super::dismiss(&b);
        super::check(&b, false).await.unwrap();
        assert!(b.st().update.dismissed, "it stays put off until it's asked for");
        super::check(&b, true).await.unwrap();
        assert!(!b.st().update.dismissed);

        *file.lock().unwrap() = None;
        assert!(super::check(&b, true).await.is_err());
        assert_eq!(b.st().update.available.as_deref(), Some("999.0.0"));
        server.abort();
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn versions() {
        assert_eq!(parse("0.2.0"), Some((0, 2, 0)));
        assert_eq!(parse("v1.10.3"), Some((1, 10, 3)));
        assert!(parse("1.2").is_none());
        assert!(parse("1.2.3.4").is_none());
        assert!(parse("1.2.3-beta").is_none());
        assert!(parse("+1.2.3").is_none());
        assert!(parse("1..3").is_none());
        assert!(parse("1.2.3<script>").is_none());
        assert!(parse("99999999999.0.0").is_none());
        assert!((0, 10, 0) > (0, 9, 9));
    }
}
