mod analysis;
mod auth;
mod autostart;
mod beatmap;
mod cut;
mod dan;
mod etterna;
mod goals;
mod judge;
pub mod lazer;
mod leaderboard;
mod live;
mod local;
mod looks;
mod osr;
pub mod player;
mod practice;
mod presence;
mod profile;
mod queue;
mod rate;
mod reader;
mod realm;
mod replays;
mod report;
mod skin;
mod skin_render;
mod server;
mod game;
mod types;
mod update;

pub use autostart::Autostart;
pub use skin::player_status;
pub use update::{Progress, Updater};

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::sync::broadcast;

use types::{Config, Queue};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const APP_NAME: &str = "Hashi";
const CLIENT_ID: &str = "mania-bridge";
const CALLBACK_PATH: &str = "/mania-bridge/callback";
// sites from before /bridge/authorize only take this one
const OLD_CALLBACK_PATH: &str = "/companella/callback";
const PRESENCE_SCOPE: &str = "companella:presence:write";
const LIVE_SCOPE: &str = "companella:live:write";
const SCOPES: [&str; 4] = [
    "companella:scores:submit",
    "companella:submissions:read",
    "companella:charts:upload",
    "companella:installation:read",
];
// dev builds talk to a local mania-hub, TRACKER_ORIGIN picks any other
const DEFAULT_ORIGIN: &str = if cfg!(debug_assertions) { "http://localhost:3000" } else { "https://mania-tracker.com" };
pub const COUNTER_PATH: &str = "/mania-bridge/";
const RECENT_PLAYS_MS: i64 = 12 * 3_600_000;
// the latest plays the list shows however long ago they were
const LATEST_PLAYS_SHOWN: usize = 20;
pub const DEFAULT_PORT: u16 = 24071;
pub const DEFAULT_HUE: u16 = 333;
pub const DEFAULT_SAT: u8 = 100;

// stable sometimes writes the .osr minutes after the results screen
const REPLAY_WAIT_MS: i64 = 30 * 60_000;
// filename ticks ~= end of play, imported replays have old ticks
const REPLAY_TICK_TOLERANCE_MS: i64 = 3 * 60_000;

// AT RX AP CN TP
const AUTOMATED_MODS: i64 = 2048 | 128 | 8192 | 4194304 | 8388608;

#[macro_export]
macro_rules! log {
    ($($t:tt)*) => {
        $crate::write_log(format!($($t)*))
    };
}

// the app has no console on windows, so it keeps a log file next to the config
static LOG_FILE: Mutex<Option<std::fs::File>> = Mutex::new(None);

#[doc(hidden)]
pub fn write_log(line: String) {
    use std::io::Write;
    let line = format!("[{}] {}", chrono::Utc::now().format("%H:%M:%S"), redact(&line, home_text()));
    println!("{line}");
    if let Some(f) = LOG_FILE.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        let _ = writeln!(f, "{line}");
    }
}

// bug reports carry the log, so it never has the player's name from their user folder
fn home_text() -> &'static str {
    static HOME: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    HOME.get_or_init(|| home().to_string_lossy().into_owned())
}

pub(crate) fn redact_log(text: &str) -> String {
    redact(text, home_text())
}

fn redact(text: &str, home: &str) -> String {
    const ENDS: [char; 7] = ['\\', '/', ',', '"', '\'', ')', '\n'];
    let mut out = text.to_string();
    if home.len() > 3 {
        let (shown, home) = if cfg!(windows) { ("%USERPROFILE%", home.to_ascii_lowercase()) } else { ("~", home.to_string()) };
        let forward = home.replace('\\', "/");
        for home in [home.as_str(), forward.as_str()] {
            let mut from = 0;
            loop {
                let seen = if cfg!(windows) { out.to_ascii_lowercase() } else { out.clone() };
                let Some(at) = seen[from..].find(home).map(|i| i + from) else { break };
                let end = at + home.len();
                // /home/jan isn't /home/janet
                if seen[end..].chars().next().is_none_or(|c| ENDS.contains(&c)) {
                    out.replace_range(at..end, shown);
                    from = at + shown.len();
                } else {
                    from = end;
                }
            }
        }
    }
    // other users' folders, wine's, short 8.3 names, and logs from before
    let lower = out.to_ascii_lowercase();
    let mut cuts = vec![];
    for marker in ["\\users\\", "/users/", "/home/"] {
        let mut from = 0;
        while let Some(i) = lower[from..].find(marker).map(|i| i + from) {
            let start = i + marker.len();
            let before = lower[..i].chars().next_back();
            let in_url = marker.starts_with('/') && before.is_some_and(|c| c.is_alphanumeric() || ".-_".contains(c));
            let len = lower[start..].find(ENDS).unwrap_or(lower.len() - start);
            if !in_url && len > 0 && &lower[start..start + len] != "<user>" {
                cuts.push(start..start + len);
            }
            from = start;
        }
    }
    cuts.sort_by_key(|r| std::cmp::Reverse(r.start));
    for r in cuts {
        out.replace_range(r, "<user>");
    }
    out
}

fn open_log_file(dir: &Path) {
    let file = dir.join("bridge.log");
    let big = std::fs::metadata(&file).is_ok_and(|m| m.len() > 1 << 20);
    let f = std::fs::OpenOptions::new().create(true).append(!big).write(true).truncate(big).open(&file);
    if let Ok(f) = f {
        *LOG_FILE.lock().unwrap_or_else(|e| e.into_inner()) = Some(f);
    }
}

pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

pub fn iso_now() -> String {
    iso_from_ms(now_ms())
}

pub fn iso_from_ms(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .unwrap_or_default()
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

fn var(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

// 12/24h: linux has it in the time locale, windows in its region settings
fn clock() -> Value {
    static CLOCK: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    CLOCK
        .get_or_init(|| {
            #[cfg(windows)]
            {
                let key = windows_registry::CURRENT_USER.open(r"Control Panel\International");
                let get = |name: &str| key.as_ref().ok().and_then(|k| k.get_string(name).ok());
                json!({ "locale": get("LocaleName"), "hour12": get("sShortTime").map(|f| !f.contains('H')) })
            }
            #[cfg(not(windows))]
            {
                // es_CR.UTF-8@euro is es-CR. C and POSIX say nothing
                let locale = ["LC_ALL", "LC_TIME", "LANG"]
                    .iter()
                    .find_map(|v| var(v))
                    .map(|l| l.split(['.', '@']).next().unwrap_or("").replace('_', "-"))
                    .filter(|l| !l.is_empty() && l != "C" && l != "POSIX");
                json!({ "locale": locale, "hour12": null })
            }
        })
        .clone()
}

fn home() -> PathBuf {
    let v = if cfg!(windows) { var("USERPROFILE") } else { var("HOME") };
    v.map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

pub struct Env {
    pub origin: String,
    // only used for the avatar accent (dev backend is on 7227)
    pub live_backend_url: String,
    pub port: u16,
    pub osu_dir: PathBuf,
    pub replay_dir: PathBuf,
    pub songs_dir: PathBuf,
    // lazer keeps everything in files/<a>/<ab>/<sha256>, the reader tells us the real folder once it sees lazer
    pub lazer_dir: PathBuf,
    pub data_dir: PathBuf,
    // where it lived before Hashi, newest first, moved over on first run
    pub old_data_dirs: Vec<PathBuf>,
    pub config_file: PathBuf,
    pub queue_file: PathBuf,
    pub chart_index_file: PathBuf,
    pub blob_dir: PathBuf,
    pub counter_origins: HashSet<String>,
    // asks mania tracker now and then whether there's a newer release, UPDATE_CHECK=0 doesn't
    pub update_check: bool,
}

impl Env {
    pub fn from_env() -> Self {
        let origin = var("TRACKER_ORIGIN").unwrap_or(DEFAULT_ORIGIN.into()).trim_end_matches('/').to_string();
        let local = regex_local(&origin);
        let live_backend_url = var("LIVE_BACKEND_URL")
            .unwrap_or_else(|| if local { "http://127.0.0.1:7227".into() } else { String::new() })
            .trim_end_matches('/')
            .to_string();
        let port: u16 = var("BRIDGE_PORT").and_then(|p| p.parse().ok()).unwrap_or(DEFAULT_PORT);
        let home = home();
        let osu_dir = var("OSU_DIR").map(PathBuf::from).unwrap_or_else(|| {
            if cfg!(windows) {
                var("LOCALAPPDATA").map(PathBuf::from).unwrap_or(home.join("AppData").join("Local")).join("osu!")
            } else {
                // osu-winello asks where to install and writes it down
                let data = var("XDG_DATA_HOME").map(PathBuf::from).unwrap_or(home.join(".local").join("share"));
                std::fs::read_to_string(data.join("osuconfig").join("osupath"))
                    .ok()
                    .map(|p| PathBuf::from(p.trim()))
                    .filter(|p| p.is_dir())
                    .unwrap_or(home.join(".local/share/osu-wine/osu!"))
            }
        });
        let lazer_dir = var("LAZER_DIR").map(PathBuf::from).unwrap_or_else(|| {
            let parent = if cfg!(windows) {
                var("APPDATA").map(PathBuf::from).unwrap_or(home.join("AppData").join("Roaming"))
            } else {
                var("XDG_DATA_HOME").map(PathBuf::from).unwrap_or(home.join(".local").join("share"))
            };
            // torii's, when it's the only one here
            let (osu, torii) = (parent.join("osu"), parent.join("osu-torii"));
            if !osu.join("client.realm").is_file() && torii.join("client.realm").is_file() {
                torii
            } else {
                osu
            }
        });
        let config_root = if cfg!(windows) {
            var("APPDATA").map(PathBuf::from).unwrap_or(home.join("AppData").join("Roaming"))
        } else {
            var("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or(home.join(".config"))
        };
        let data_dir = var("BRIDGE_DATA_DIR").map(PathBuf::from).unwrap_or(config_root.join(if cfg!(windows) { "Hashi" } else { "hashi" }));
        let old_data_dirs = match var("BRIDGE_DATA_DIR") {
            Some(_) => vec![],
            None => vec![config_root.join("mania-bridge"), config_root.join("mania-bridge-test")],
        };
        let counter_origins = HashSet::from([
            format!("http://127.0.0.1:{port}"),
            format!("http://localhost:{port}"),
        ]);
        Env {
            replay_dir: osu_dir.join("Data").join("r"),
            songs_dir: var("OSU_SONGS_DIR").map(PathBuf::from).unwrap_or(osu_dir.join("Songs")),
            osu_dir,
            lazer_dir,
            config_file: PathBuf::new(),
            queue_file: PathBuf::new(),
            chart_index_file: PathBuf::new(),
            blob_dir: PathBuf::new(),
            data_dir: PathBuf::new(),
            old_data_dirs,
            origin,
            live_backend_url,
            port,
            counter_origins,
            update_check: var("UPDATE_CHECK").as_deref() != Some("0"),
        }
        .with_data_dir(data_dir)
    }

    fn with_data_dir(mut self, dir: PathBuf) -> Self {
        self.config_file = dir.join("config.json");
        self.queue_file = dir.join("queue.json");
        self.chart_index_file = dir.join("chart-index.json");
        self.blob_dir = dir.join("blobs");
        self.data_dir = dir;
        self
    }

    pub fn counter_url(&self) -> String {
        format!("http://127.0.0.1:{}{COUNTER_PATH}", self.port)
    }
}

fn regex_local(origin: &str) -> bool {
    let rest = match origin.strip_prefix("http://") {
        Some(r) => r,
        None => return false,
    };
    let host = rest.split(':').next().unwrap_or("");
    let port_ok = rest.split_once(':').is_none_or(|(_, p)| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()));
    (host == "localhost" || host == "127.0.0.1") && port_ok && !rest.contains('/')
}

// what the window wants from the helper: a line like "hide", "on-top on" or "overlay-size <w> <h>"
pub type WindowHandler = Arc<dyn Fn(&str) + Send + Sync>;

#[derive(Default)]
pub struct Options {
    // the counter shows "hide to tray" when there is one
    pub tray: bool,
    // the counter draws its own title bar (windows, no system frame)
    pub titlebar: bool,
    // None: the helper on its own, there's no window for those buttons
    pub on_window: Option<WindowHandler>,
    // also write the log to bridge.log in the data folder
    pub log_file: bool,
    // the app installs updates itself, None: the counter links to the download page
    pub updater: Option<Arc<dyn Updater>>,
    // the app can open when you log in, None: no such setting
    pub autostart: Option<Arc<dyn Autostart>>,
}

// disconnected | connecting | connected | not_in_beta | revoked | error | offline | disabled
pub(crate) struct ConnState {
    pub status: String,
    pub message: Option<String>,
    pub authorize_url: Option<String>,
}

#[derive(Default, Clone)]
pub(crate) struct Profile {
    pub user_id: Value,
    pub avatar_url: Option<String>,
    pub accent: Option<String>,
}

pub(crate) struct State {
    pub config: Config,
    pub queue: Queue,
    pub caps: Option<Value>,
    pub dpop_nonce: Option<String>,
    pub direct_down_until: i64,
    // an upload stalled this session: some networks stop a connection after its first 16 KB
    pub stalled: bool,
    pub access_token: Option<String>,
    pub access_expires_at: i64,
    pub signing_key: Option<p256::ecdsa::SigningKey>,
    pub connection: ConnState,
    pub connect_attempt: Option<Arc<auth::Attempt>>,
    pub profile: Profile,
    pub reader: game::ReaderState,
    pub replays: replays::Replays,
    pub chart_index: Option<HashMap<String, replays::ChartEntry>>,
    pub pump: queue::PumpState,
    pub presence: presence::PresenceState,
    pub live: live::LiveState,
    pub boards: leaderboard::Boards,
    pub looks: looks::Looks,
    pub dans: dan::Dans,
    pub update: update::UpdateState,
    pub autostart: Option<bool>,
    pub local: local::Local,
}

impl State {
    pub(crate) fn sends_no_plays(&self) -> bool {
        self.config.settings.as_ref().is_some_and(|x| x.presence_only)
    }

    pub(crate) fn analyzes(&self) -> bool {
        !self.config.settings.as_ref().is_some_and(|x| x.hide_analysis)
    }
}

pub struct Bridge {
    pub env: Env,
    pub(crate) opts: Options,
    st: Mutex<State>,
    http: reqwest::Client,
    // nothing kept open, every request dials again
    http_fresh: reqwest::Client,
    rt: tokio::runtime::Handle,
    session_id: String,
    session_started_at: String,
    events: broadcast::Sender<Arc<str>>,
    live_events: broadcast::Sender<Arc<str>>,
    broadcast_pending: AtomicBool,
    wake_gen: AtomicU64,
    queue_write: tokio::sync::Mutex<()>,
    config_write: tokio::sync::Mutex<()>,
}

impl Bridge {
    pub(crate) fn client(&self) -> &reqwest::Client {
        if self.st().stalled {
            &self.http_fresh
        } else {
            &self.http
        }
    }

    pub(crate) fn st(&self) -> MutexGuard<'_, State> {
        self.st.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn spawn<F: std::future::Future<Output = ()> + Send + 'static>(&self, f: F) {
        self.rt.spawn(f);
    }

    pub(crate) fn broadcast(self: &Arc<Self>) {
        if self.broadcast_pending.swap(true, Ordering::SeqCst) {
            return;
        }
        let b = self.clone();
        self.spawn(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            b.broadcast_pending.store(false, Ordering::SeqCst);
            let data = format!("data: {}\n\n", b.snapshot());
            let _ = b.events.send(data.into());
        });
    }

    // a play's accuracy as it goes, to the pages that asked for it and no others: it changes a few
    // times a second, and in a snapshot every page would draw itself again each time
    pub(crate) fn broadcast_clock(&self, etterna: bool, clock: &Option<Value>) {
        if self.live_events.receiver_count() > 0 {
            let _ = self.live_events.send(format!("event: clock\ndata: {}\n\n", json!({ "etterna": etterna, "clock": clock })).into());
        }
    }

    pub(crate) fn broadcast_live(&self, etterna: bool, live: &Option<Value>) {
        if self.live_events.receiver_count() > 0 {
            let _ = self.live_events.send(format!("event: live
data: {}

", json!({ "etterna": etterna, "live": live })).into());
        }
    }

    pub(crate) fn snapshot(&self) -> Value {
        let theme = self.theme();
        let autostart = autostart::public(self);
        let s = self.st();
        let profile = s.config.connection.as_ref().map(|c| crate::types::text(&c.username)).filter(|u| !u.is_empty() && u != "null");
        let items: Vec<&types::Item> = {
            // restarting the app shouldn't hide what was just played, and the latest few always show
            // so a fresh start isn't an empty list
            let recent = iso_from_ms(now_ms() - RECENT_PLAYS_MS);
            let mut v: Vec<&types::Item> = s.queue.items.iter().collect();
            v.sort_by(|a, b| b.captured_at.cmp(&a.captured_at));
            v.into_iter()
                .enumerate()
                .filter(|(n, i)| {
                    *n < LATEST_PLAYS_SHOWN || i.session_id == self.session_id || i.captured_at >= recent || ["waiting_replay", "send", "poll", "held"].contains(&i.phase.as_str())
                })
                .map(|(_, i)| i)
                .collect()
        };
        let picked = s.config.settings.as_ref().and_then(|x| x.songs_dir.clone());
        let found = s.reader.stable_dirs.as_ref().map(|(_, songs)| songs.to_string_lossy().into_owned());
        let songs = (picked.is_some() || found.is_some()).then(|| json!({ "picked": picked.is_some(), "missing": !picked.as_ref().or(found.as_ref()).is_some_and(|p| Path::new(p).is_dir()), "path": picked.or(found) }));
        json!({
            "version": VERSION,
            "sessionStartedAt": self.session_started_at,
            "connection": auth::connection_summary(&self.env, &s),
            "tray": self.opts.tray,
            "titlebar": self.opts.titlebar,
            "clock": clock(),
            "reader": s.reader.public(),
            "presence": {
                "enabled": s.config.settings.as_ref().is_some_and(|x| x.presence),
                "status": s.presence.status,
                "message": s.presence.message,
            },
            "live": {
                "enabled": s.config.settings.as_ref().is_some_and(|x| x.live),
                "status": s.live.status,
                "message": s.live.message,
                "viewers": s.live.viewers,
                "watchUrl": s.live.watch_url,
            },
            "theme": { "hue": theme.0, "sat": theme.1 },
            "update": s.update.public(update::can_install(self)),
            "autostart": autostart,
            "startInTray": self.opts.tray.then(|| s.config.settings.as_ref().is_some_and(|x| x.start_in_tray)),
            "onTop": self.opts.on_window.is_some().then(|| s.config.settings.as_ref().is_some_and(|x| x.on_top)),
            "uiScale": self.opts.on_window.is_some().then(|| ui_scale(s.config.settings.as_ref())),
            "sendPlays": !s.sends_no_plays(),
            "showDans": !s.config.settings.as_ref().is_some_and(|x| x.hide_dans),
            "analysis": s.analyzes(),
            "skipConnect": s.config.settings.as_ref().is_some_and(|x| x.skip_connect),
            // stands in for the account name when there's none
            "player": s.queue.items.iter().filter(|i| i.play.player_name.as_str().is_some_and(|n| !n.is_empty())).max_by(|a, b| a.captured_at.cmp(&b.captured_at)).map(|i| &i.play.player_name),
            "thumb": if s.config.settings.as_ref().is_some_and(|x| x.thumb_right) { "right" } else { "left" },
            // only for someone who plays stable
            "songs": songs,
            "guideRead": s.config.settings.as_ref().is_some_and(|x| x.guide_read),
            // what to tell someone whose metronome stays silent
            "soundHelp": if !cfg!(target_os = "linux") {
                None
            } else if std::env::var_os("APPIMAGE").is_some_and(|p| !p.is_empty()) {
                Some("appimage")
            } else {
                Some("gstreamer")
            },
            // false once the site said it takes no reports, null before it was asked
            "reports": s.caps.as_ref().map(|c| c.get("bug_reports").is_some_and(Value::is_object)),
            "localPlays": local::limits(s.caps.as_ref()).is_some(),
            "goals": goals::public(self),
            "plays": items.into_iter().map(|i| queue::public_item(i, &self.env.origin, profile.as_deref())).collect::<Vec<_>>(),
        })
    }

    // where the reader says stable is, it can be installed anywhere
    pub(crate) fn replay_dir(&self) -> PathBuf {
        self.st().reader.stable_dirs.as_ref().map(|(game, _)| game.join("Data").join("r")).unwrap_or_else(|| self.env.replay_dir.clone())
    }

    pub(crate) fn songs_dir(&self) -> PathBuf {
        let s = self.st();
        let picked = s.config.settings.as_ref().and_then(|x| x.songs_dir.as_deref()).map(PathBuf::from);
        picked.or_else(|| s.reader.stable_dirs.as_ref().map(|(_, songs)| songs.clone())).unwrap_or_else(|| self.env.songs_dir.clone())
    }

    // None goes back to the folder the reader finds
    pub(crate) async fn set_songs_dir(self: &Arc<Self>, dir: Option<PathBuf>) -> bool {
        match &dir {
            Some(d) => log!("songs folder picked: {}", d.display()),
            None => log!("songs folder back to the one osu! says"),
        }
        {
            let mut s = self.st();
            s.config.settings.get_or_insert_with(Default::default).songs_dir = dir.map(|d| d.to_string_lossy().into_owned());
            // worked out again on the reader's next line
            s.reader.stable_folders = None;
        }
        let saved = self.save_config().await;
        self.broadcast();
        saved
    }

    pub fn theme(&self) -> (u16, u8) {
        let s = self.st();
        let set = s.config.settings.as_ref();
        (
            set.and_then(|x| x.theme_hue).filter(|h| *h < 360).unwrap_or(DEFAULT_HUE),
            set.and_then(|x| x.theme_sat).filter(|v| *v <= 100).unwrap_or(DEFAULT_SAT),
        )
    }

    pub(crate) async fn set_theme(self: &Arc<Self>, hue: u16, sat: u8) -> bool {
        {
            let mut s = self.st();
            let set = s.config.settings.get_or_insert_with(Default::default);
            set.theme_hue = (hue != DEFAULT_HUE).then_some(hue);
            set.theme_sat = (sat != DEFAULT_SAT).then_some(sat);
        }
        let saved = self.save_config().await;
        self.broadcast();
        saved
    }

    pub(crate) async fn set_send_plays(self: &Arc<Self>, on: bool) -> bool {
        self.st().config.settings.get_or_insert_with(Default::default).presence_only = !on;
        let saved = self.save_config().await;
        log!("sending plays {}", if on { "on" } else { "off" });
        self.broadcast();
        if on {
            queue::wake_queue(self, 0);
        }
        saved
    }

    pub(crate) async fn set_show_dans(self: &Arc<Self>, on: bool) -> bool {
        self.st().config.settings.get_or_insert_with(Default::default).hide_dans = !on;
        let saved = self.save_config().await;
        self.broadcast();
        saved
    }

    pub(crate) async fn set_skip_connect(self: &Arc<Self>, on: bool) -> bool {
        self.st().config.settings.get_or_insert_with(Default::default).skip_connect = on;
        let saved = self.save_config().await;
        self.broadcast();
        saved
    }

    pub(crate) async fn set_analysis(self: &Arc<Self>, on: bool) -> bool {
        self.st().config.settings.get_or_insert_with(Default::default).hide_analysis = !on;
        let saved = self.save_config().await;
        self.broadcast();
        saved
    }

    // back to the usual layout drops the entry, so it follows the thumb setting again
    pub(crate) async fn set_finger(self: &Arc<Self>, keys: usize, column: usize, finger: &str) -> bool {
        {
            let mut s = self.st();
            let fingers = &mut s.config.settings.get_or_insert_with(Default::default).fingers;
            let usual = analysis::usual_finger_names(keys);
            let list = fingers.entry(keys.to_string()).or_insert_with(|| usual.clone());
            if list.len() != keys {
                *list = usual.clone();
            }
            list[column] = finger.into();
            if *list == usual {
                fingers.remove(&keys.to_string());
            }
        }
        let saved = self.save_config().await;
        self.broadcast();
        saved
    }

    pub(crate) async fn read_guide(self: &Arc<Self>) -> bool {
        self.st().config.settings.get_or_insert_with(Default::default).guide_read = true;
        let saved = self.save_config().await;
        self.broadcast();
        saved
    }

    pub fn starts_in_tray(&self) -> bool {
        self.opts.tray && self.st().config.settings.as_ref().is_some_and(|x| x.start_in_tray)
    }

    pub(crate) async fn set_start_in_tray(self: &Arc<Self>, on: bool) -> bool {
        self.st().config.settings.get_or_insert_with(Default::default).start_in_tray = on;
        let saved = self.save_config().await;
        log!("starting in the tray {}", if on { "on" } else { "off" });
        self.broadcast();
        saved
    }

    pub(crate) async fn set_thumb(self: &Arc<Self>, right: bool) -> bool {
        self.st().config.settings.get_or_insert_with(Default::default).thumb_right = right;
        let saved = self.save_config().await;
        self.broadcast();
        saved
    }

    pub fn ui_scale(&self) -> u16 {
        ui_scale(self.st().config.settings.as_ref())
    }

    pub(crate) async fn set_ui_scale(self: &Arc<Self>, percent: u16) -> bool {
        self.st().config.settings.get_or_insert_with(Default::default).ui_scale = (percent != 100).then_some(percent);
        self.window_action(&format!("zoom {percent}"));
        let saved = self.save_config().await;
        self.broadcast();
        saved
    }

    pub fn on_top(&self) -> bool {
        self.st().config.settings.as_ref().is_some_and(|x| x.on_top)
    }

    pub(crate) async fn set_on_top(self: &Arc<Self>, on: bool) -> bool {
        self.st().config.settings.get_or_insert_with(Default::default).on_top = on;
        self.window_action(if on { "on-top on" } else { "on-top off" });
        let saved = self.save_config().await;
        self.broadcast();
        saved
    }

    // false if it couldn't be written (logged)
    pub(crate) async fn save_config(&self) -> bool {
        let _turn = self.config_write.lock().await;
        let data = serde_json::to_value(&self.st().config).unwrap_or(Value::Null);
        match write_json_file(&self.env.config_file, &data).await {
            Ok(()) => true,
            Err(e) => {
                log!("config save failed: {e}");
                false
            }
        }
    }

    pub(crate) async fn save_queue(&self) {
        let _turn = self.queue_write.lock().await;
        let data = self.st().queue.to_value();
        if let Err(e) = write_json_file(&self.env.queue_file, &data).await {
            log!("queue save failed: {e}");
        }
    }

    pub(crate) fn save_queue_later(self: &Arc<Self>) {
        let b = self.clone();
        self.spawn(async move { b.save_queue().await });
    }

    pub(crate) fn open_browser(&self, url: &str) {
        open_url(url);
    }

    pub(crate) fn window_action(&self, name: &str) {
        if let Some(handler) = &self.opts.on_window {
            handler(name);
        }
    }

    pub async fn shutdown(self: &Arc<Self>) {
        if self.st().presence.sent.is_some() {
            let _ = tokio::time::timeout(Duration::from_millis(1500), presence::clear_presence(self)).await;
        }
        let _ = tokio::time::timeout(Duration::from_millis(1500), live::stop(self)).await;
        local::save(self).await;
        let _turn = self.queue_write.lock().await;
    }
}

// cap for files read whole from folders anything can write to
pub(crate) const MAX_REPLAY_BYTES: u64 = 64 << 20;
pub(crate) const MAX_CHART_BYTES: u64 = 16 << 20;
pub(crate) const MAX_IMAGE_BYTES: u64 = 32 << 20;

fn too_big(file: &Path, max: u64) -> std::io::Error {
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    std::io::Error::other(format!("{name} is bigger than {} MB.", max >> 20))
}

pub(crate) async fn read_capped(file: &Path, max: u64) -> std::io::Result<Vec<u8>> {
    use tokio::io::AsyncReadExt;
    let f = tokio::fs::File::open(file).await?;
    let len = f.metadata().await?.len();
    if len > max {
        return Err(too_big(file, max));
    }
    let mut bytes = Vec::with_capacity(len as usize);
    f.take(max + 1).read_to_end(&mut bytes).await?;
    if bytes.len() as u64 > max {
        return Err(too_big(file, max));
    }
    Ok(bytes)
}

pub(crate) fn read_capped_sync(file: &Path, max: u64) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let f = std::fs::File::open(file)?;
    let len = f.metadata()?.len();
    if len > max {
        return Err(too_big(file, max));
    }
    let mut bytes = Vec::with_capacity(len as usize);
    f.take(max + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max {
        return Err(too_big(file, max));
    }
    Ok(bytes)
}

pub fn open_url(url: &str) {
    if let Err(e) = open::that_detached(url) {
        log!("could not open the browser: {e}");
    }
}

pub(crate) async fn read_json_file(file: &Path) -> Option<Value> {
    let text = tokio::fs::read_to_string(file).await.ok()?;
    serde_json::from_str(&text).ok()
}

pub(crate) async fn write_json_file(file: &Path, data: &Value) -> std::io::Result<()> {
    let text = serde_json::to_string_pretty(data).map_err(std::io::Error::other)?;
    write_file(file, text.as_bytes()).await
}

// written beside it and renamed over it, so it's never left half written
pub(crate) async fn write_file(file: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        create_private_dir(dir).await?;
    }
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let ext = file.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = file.with_extension(format!("{ext}.{}.{}.tmp", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let result = match write_private(&tmp, bytes).await {
        Ok(()) => tokio::fs::rename(&tmp, file).await,
        Err(e) => Err(e),
    };
    if result.is_err() {
        let _ = tokio::fs::remove_file(&tmp).await;
    }
    result
}

pub(crate) async fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    let mut b = tokio::fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    b.mode(0o700);
    b.create(dir).await
}

pub(crate) async fn write_private(file: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use tokio::io::AsyncWriteExt;
    let mut o = tokio::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    o.mode(0o600);
    let mut f = o.open(file).await?;
    f.write_all(bytes).await?;
    // on disk before it's renamed over the old one, or a crash can leave an empty file
    f.sync_all().await
}

// a file that's there but unreadable is set aside, not written over with an empty one
async fn keep_broken(file: &Path) {
    if tokio::fs::metadata(file).await.is_ok_and(|m| m.len() > 0) {
        let to = file.with_extension(format!("broken-{}.json", now_ms()));
        log!("{} can't be read, kept as {}", file.display(), to.display());
        let _ = tokio::fs::rename(file, &to).await;
    }
}

pub async fn start(opts: Options) -> Result<Arc<Bridge>, String> {
    let mut env = Env::from_env();

    let mut not_moved = None;
    let old = env.old_data_dirs.iter().find(|d| d.exists()).cloned();
    if let Some(old) = old.filter(|_| !env.data_dir.exists()) {
        if let Err(e) = tokio::fs::rename(&old, &env.data_dir).await {
            // windows won't move it while something in it is open, e.g. a tosu an older version downloaded. next start tries again
            not_moved = Some(format!("could not move {} to {}: {e}", old.display(), env.data_dir.display()));
            env = env.with_data_dir(old);
        }
    }
    create_private_dir(&env.data_dir).await.map_err(|e| format!("cannot create {}: {e}", env.data_dir.display()))?;
    if opts.log_file {
        open_log_file(&env.data_dir);
    }
    crate::skin_render::set_uploads_dir(env.data_dir.join("skin-images"));
    if let Some(why) = not_moved {
        log!("{why}");
    }
    let config: Config = match read_json_file(&env.config_file).await.map(serde_json::from_value) {
        Some(Ok(c)) => c,
        Some(Err(e)) => {
            log!("config.json can't be read ({e}), starting over");
            keep_broken(&env.config_file).await;
            Config::default()
        }
        None => {
            keep_broken(&env.config_file).await;
            Config::default()
        }
    };
    let queue = read_json_file(&env.queue_file).await;
    if queue.is_none() {
        keep_broken(&env.queue_file).await;
    }
    let mut queue = queue.map(Queue::from_value).unwrap_or_default();

    // can't match these after a restart
    for item in &mut queue.items {
        if item.phase == "waiting_replay" {
            item.phase = "failed".into();
            item.error = types::ItemError::new("no_replay", "The helper stopped before the replay was saved.");
        }
        if item.phase == "send" || item.phase == "poll" {
            item.next_attempt_at = 0;
        }
    }

    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(format!("mania-bridge/{VERSION}"))
        .build()
        .map_err(|e| e.to_string())?;
    let http_fresh = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(format!("mania-bridge/{VERSION}"))
        .http1_only()
        .pool_max_idle_per_host(0)
        .build()
        .map_err(|e| e.to_string())?;

    // after an update the old copy can still be letting go of the port
    let mut tries = 0;
    let listener = loop {
        match tokio::net::TcpListener::bind(("127.0.0.1", env.port)).await {
            Ok(l) => break l,
            Err(e) if tries < 20 && e.kind() == std::io::ErrorKind::AddrInUse => {
                tries += 1;
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
            Err(e) => return Err(format!("cannot listen on 127.0.0.1:{}: {e}", env.port)),
        }
    };

    let lazer_files = env.lazer_dir.join("files");
    let bridge = Arc::new(Bridge {
        opts,
        st: Mutex::new(State {
            config,
            queue,
            caps: None,
            dpop_nonce: None,
            direct_down_until: 0,
            stalled: false,
            access_token: None,
            access_expires_at: 0,
            signing_key: None,
            connection: ConnState { status: "disconnected".into(), message: None, authorize_url: None },
            connect_attempt: None,
            profile: Profile::default(),
            reader: game::ReaderState::new(lazer_files),
            replays: replays::Replays::default(),
            chart_index: None,
            pump: queue::PumpState::default(),
            presence: presence::PresenceState::default(),
            live: Default::default(),
            boards: Default::default(),
            looks: Default::default(),
            dans: Default::default(),
            update: update::UpdateState::default(),
            autostart: None,
            local: Default::default(),
        }),
        http,
        http_fresh,
        rt: tokio::runtime::Handle::current(),
        session_id: uuid::Uuid::new_v4().to_string(),
        session_started_at: iso_now(),
        events: broadcast::channel(64).0,
        live_events: broadcast::channel(16).0,
        broadcast_pending: AtomicBool::new(false),
        wake_gen: AtomicU64::new(0),
        queue_write: tokio::sync::Mutex::new(()),
        config_write: tokio::sync::Mutex::new(()),
        env,
    });

    queue::prune_queue(&bridge).await;
    bridge.save_queue().await;

    log!("mania-bridge {VERSION}");
    log!(
        "server {}, osu! at {}, data in {}",
        bridge.env.origin,
        bridge.env.osu_dir.display(),
        bridge.env.data_dir.display()
    );
    server::serve(&bridge, listener);
    replays::watch_replay_dir(&bridge);
    reader::start(&bridge);
    game::watch_osu_frames(&bridge);
    server::watch_counter(&bridge);
    update::watch_updates(&bridge);
    autostart::load(&bridge);
    local::resume(&bridge).await;

    let b = bridge.clone();
    bridge.spawn(async move {
        let has_token = b.st().config.connection.as_ref().is_some_and(|c| c.refresh_token.is_some());
        if has_token {
            auth::set_connection(&b, "offline", Some("Checking the connection.".into()));
            auth::check_connection(&b).await;
        } else if let Err(e) = auth::load_capabilities(&b).await {
            log!("capabilities: {e}");
        }

        let mut minute = tokio::time::interval(Duration::from_secs(60));
        let mut five = tokio::time::interval(Duration::from_secs(5));
        let mut tick = tokio::time::interval(Duration::from_millis(presence::PRESENCE_TICK_MS));
        // not every tick missed while the computer slept, all at once
        for t in [&mut minute, &mut five, &mut tick] {
            t.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        }
        minute.tick().await;
        let mut minutes = 0u32;
        loop {
            tokio::select! {
                _ = minute.tick() => {
                    minutes += 1;
                    // it can stay up for weeks in the tray
                    if minutes.is_multiple_of(24 * 60) {
                        let b = b.clone();
                        b.clone().spawn(async move {
                            if queue::prune_queue(&b).await {
                                b.save_queue().await;
                                b.broadcast();
                            }
                        });
                    }
                    // picks up a new api_base_url without a restart, keeps the old ones if the site is down
                    if minutes.is_multiple_of(60) {
                        let b = b.clone();
                        b.clone().spawn(async move {
                            if let Err(e) = auth::load_capabilities(&b).await {
                                log!("capabilities: {e}");
                            }
                        });
                    }
                    let status = b.st().connection.status.clone();
                    if status == "offline" || status == "not_in_beta" {
                        let b = b.clone();
                        b.clone().spawn(async move { auth::check_connection(&b).await });
                    } else if status == "connected" {
                        queue::wake_queue(&b, 0);
                    }
                }
                _ = five.tick() => {
                    let (b1, b2) = (b.clone(), b.clone());
                    b.clone().spawn(async move { replays::match_replays(&b1).await });
                    b.clone().spawn(async move {
                        let _ = tokio::task::spawn_blocking(move || etterna::app::tick(&b2)).await;
                    });
                }
                _ = tick.tick() => {
                    let (b1, b2) = (b.clone(), b.clone());
                    b.clone().spawn(async move { presence::presence_tick(&b1).await });
                    b.clone().spawn(async move { live::live_tick(&b2).await });
                }
            }
        }
    });

    Ok(bridge)
}

pub const UI_SCALE: std::ops::RangeInclusive<u16> = 80..=150;

fn ui_scale(settings: Option<&types::Settings>) -> u16 {
    settings.and_then(|x| x.ui_scale).filter(|p| UI_SCALE.contains(p)).unwrap_or(100)
}

#[cfg(test)]
pub(crate) mod tests {
    #[test]
    fn logs_leave_out_user_folders() {
        let home = if cfg!(windows) { r"C:\Users\Jane Doe" } else { "/home/jane" };
        let line = if cfg!(windows) { r"osu! is in c:\users\jane doe\AppData\Local\osu!, its songs in D:\Songs" } else { "osu! is in /home/jane/.local/share/osu-wine/osu!, its songs in /home/jane/Songs" };
        let want = if cfg!(windows) { r"osu! is in %USERPROFILE%\AppData\Local\osu!, its songs in D:\Songs" } else { "osu! is in ~/.local/share/osu-wine/osu!, its songs in ~/Songs" };
        assert_eq!(crate::redact(line, home), want);
        assert_eq!(crate::redact(r"replays: looking in C:\Users\Jane Doe\AppData\Local\osu!\Data\r", "/x/y"), r"replays: looking in C:\Users\<user>\AppData\Local\osu!\Data\r");
        assert_eq!(crate::redact(r"wine: C:\users\JANEDO~1\osu!", "/x/y"), r"wine: C:\users\<user>\osu!");
        assert_eq!(crate::redact("in /home/jane, and /Users/jane/osu", "/x/y"), "in /home/<user>, and /Users/<user>/osu");
        assert_eq!(crate::redact("upload part /api/users/12/replay: 500", "/x/y"), "upload part /api/users/12/replay: 500");
        assert_eq!(crate::redact("nothing here", "/x/y"), "nothing here");
        let shown = if cfg!(windows) { "%USERPROFILE%" } else { "~" };
        assert_eq!(crate::redact("/home/janet/a and /home/jan/b", "/home/jan"), format!("/home/<user>/a and {shown}/b"));
    }

    #[tokio::test]
    async fn capped_reads() {
        let dir = std::env::temp_dir().join(format!("mania-bridge-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.osr");
        std::fs::write(&file, vec![7u8; 100]).unwrap();
        assert_eq!(crate::read_capped(&file, 100).await.unwrap().len(), 100);
        assert!(crate::read_capped(&file, 99).await.is_err());
        assert_eq!(crate::read_capped_sync(&file, 100).unwrap().len(), 100);
        assert!(crate::read_capped_sync(&file, 99).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn json_writes_at_once() {
        let dir = std::env::temp_dir().join(format!("mania-bridge-test-{}", uuid::Uuid::new_v4()));
        let file = dir.join("config.json");
        let writes: Vec<_> = (0..50)
            .map(|i| {
                let file = file.clone();
                tokio::spawn(async move { crate::write_json_file(&file, &serde_json::json!({ "n": i })).await })
            })
            .collect();
        for w in writes {
            w.await.unwrap().unwrap();
        }
        assert!(crate::read_json_file(&file).await.is_some());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    pub fn blank_state() -> crate::State {
        crate::State {
            config: Default::default(),
            queue: Default::default(),
            caps: None,
            dpop_nonce: None,
            direct_down_until: 0,
            stalled: false,
            access_token: None,
            access_expires_at: 0,
            signing_key: None,
            connection: crate::ConnState { status: "disconnected".into(), message: None, authorize_url: None },
            connect_attempt: None,
            profile: Default::default(),
            reader: crate::game::ReaderState::new(Default::default()),
            replays: Default::default(),
            chart_index: None,
            pump: Default::default(),
            presence: Default::default(),
            live: Default::default(),
            boards: Default::default(),
            looks: Default::default(),
            dans: Default::default(),
            update: Default::default(),
            autostart: None,
            local: Default::default(),
        }
    }
}
