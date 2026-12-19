// where things sit in one Etterna build. globals are offsets from where the executable is mapped,
// fields offsets inside their struct. Linux's are read with gdb from the build's DWARF. Windows ships
// no symbols: its globals were found in a running copy, and its fields are Linux's, moved where
// Microsoft's standard library makes a container a different size

#[derive(Debug)]
pub struct Layout {
    pub version: &'static str,
    // Linux: the ELF build id. Windows: the PDB's GUID and age
    pub build_id: &'static str,
    // Microsoft's std::string and std::map, not libstdc++'s
    pub msvc: bool,

    pub gamestate: u64,
    pub statsman: u64,
    // ScreenManagerUtil::g_ScreenStack, a std::vector<LoadedScreen>
    pub screen_stack: u64,
    pub loaded_screen_size: u64,
    pub actor_name: u64,

    pub gs_cur_song: u64,
    pub gs_cur_steps: u64,
    pub gs_position: u64,
    pub gs_song_options: u64,
    pub gs_player_state: u64,
    pub gs_paused: u64,
    pub position_music_seconds: u64,
    pub song_options_rate: u64,
    pub song_options_size: u64,

    pub song_dir: u64,
    pub song_file: u64,
    pub song_group: u64,
    pub song_title: u64,
    pub song_artist: u64,

    pub steps_diff_by_rate: u64,
    pub steps_first_second: u64,
    pub steps_last_second: u64,
    pub steps_type: u64,
    pub steps_chartkey: u64,
    pub steps_difficulty: u64,
    pub steps_meter: u64,

    pub stats_cur_stage: u64,
    pub stage_player: u64,
    // StageStats::m_bUsedAutoplay: autoplay was on at some point. 0.74 and later save no score then;
    // 0.72 saves one if it's off again by the end
    pub stage_used_autoplay: u64,
    pub pss_failed: u64,
    pub pss_cur_wife: u64,
    pub pss_max_wife: u64,
    pub pss_timing_scale: u64,
    pub pss_offsets: u64,
    pub pss_rows: u64,
    pub pss_tracks: u64,
    pub pss_input_data: u64,
    pub pss_tap_note_scores: u64,
    pub pss_hold_note_scores: u64,
    pub pss_cur_combo: u64,
    pub pss_max_combo: u64,
    pub input_event_size: u64,

    pub ps_player_options: u64,
    pub ps_health_state: u64,
    pub ps_num_cols: u64,
    pub po_time_spacing: u64,
    pub po_max_scroll_bpm: u64,
    pub po_scroll_speed: u64,
    pub po_scroll_bpm: u64,

    // the chart as played, modifiers applied: ScreenGameplay::m_vPlayerInfo, PlayerInfo::m_pPlayer,
    // Player::m_bLoaded and its NoteData& (a pointer), whose m_TapNotes is a std::map<int, TapNote>
    // per track. Before 0.75 m_vPlayerInfo is the one PlayerInfo, not a vector of them
    pub sg_player_info: u64,
    pub player_info_inline: bool,
    pub player_info_size: u64,
    pub pi_player: u64,
    pub player_loaded: u64,
    pub player_note_data: u64,
    pub tap_note_duration: u64,
}

const LINUX_0_75_1: Layout = Layout {
    version: "0.75.1 linux",
    build_id: "37cdbb702600eec5b50a5534c7da05ec152f4550",
    msvc: false,

    gamestate: 0x14f0cb8,
    statsman: 0x14f3780,
    screen_stack: 0x14f3020,
    loaded_screen_size: 48,
    actor_name: 88,

    gs_cur_song: 416,
    gs_cur_steps: 440,
    gs_position: 456,
    gs_song_options: 528,
    gs_player_state: 640,
    gs_paused: 1012,
    position_music_seconds: 0,
    song_options_rate: 4,
    song_options_size: 24,

    song_dir: 0,
    song_file: 96,
    song_group: 128,
    song_title: 168,
    song_artist: 232,

    steps_diff_by_rate: 424,
    steps_first_second: 472,
    steps_last_second: 476,
    steps_type: 480,
    steps_chartkey: 560,
    steps_difficulty: 784,
    steps_meter: 788,

    stats_cur_stage: 0,
    stage_player: 64,
    stage_used_autoplay: 57,
    pss_failed: 84,
    pss_cur_wife: 108,
    pss_max_wife: 112,
    pss_timing_scale: 116,
    pss_offsets: 168,
    pss_rows: 192,
    pss_tracks: 240,
    pss_input_data: 264,
    pss_tap_note_scores: 312,
    pss_hold_note_scores: 356,
    pss_cur_combo: 372,
    pss_max_combo: 376,
    input_event_size: 44,

    ps_player_options: 64,
    ps_health_state: 1964,
    ps_num_cols: 2028,
    po_time_spacing: 20,
    po_max_scroll_bpm: 28,
    po_scroll_speed: 36,
    po_scroll_bpm: 44,

    sg_player_info: 18768,
    player_info_inline: false,
    player_info_size: 824,
    pi_player: 808,
    player_loaded: 1048,
    player_note_data: 1144,
    tap_note_duration: 28,
};

const WINDOWS_0_75_1: Layout = Layout {
    version: "0.75.1 windows",
    build_id: "cb66cdada7c94b67884f239cccdf0b532",
    msvc: true,

    gamestate: 0x271a860,
    statsman: 0x271dcf0,
    screen_stack: 0x271d558,
    loaded_screen_size: 48,
    actor_name: 88,

    gs_cur_song: 416,
    gs_cur_steps: 440,
    gs_position: 456,
    gs_song_options: 528,
    gs_player_state: 640,
    gs_paused: 1012,
    position_music_seconds: 0,
    song_options_rate: 4,
    song_options_size: 24,

    song_dir: 0,
    song_file: 96,
    song_group: 128,
    song_title: 168,
    song_artist: 232,

    steps_diff_by_rate: 424,
    steps_first_second: 472,
    steps_last_second: 476,
    steps_type: 480,
    steps_chartkey: 560,
    steps_difficulty: 784,
    steps_meter: 788,

    stats_cur_stage: 0,
    stage_player: 64,
    stage_used_autoplay: 57,
    pss_failed: 84,
    pss_cur_wife: 108,
    pss_max_wife: 112,
    pss_timing_scale: 116,
    pss_offsets: 168,
    pss_rows: 192,
    pss_tracks: 240,
    pss_input_data: 264,
    pss_tap_note_scores: 312,
    pss_hold_note_scores: 356,
    pss_cur_combo: 372,
    pss_max_combo: 376,
    input_event_size: 44,

    ps_player_options: 64,
    ps_health_state: 1964,
    ps_num_cols: 2028,
    po_time_spacing: 20,
    po_max_scroll_bpm: 28,
    po_scroll_speed: 36,
    po_scroll_bpm: 44,

    // PlayerInfo's NoteData holds two std::sets, 48 bytes each in libstdc++ and 16 here
    sg_player_info: 18320,
    player_info_inline: false,
    player_info_size: 760,
    pi_player: 744,
    player_loaded: 1016,
    player_note_data: 1112,
    tap_note_duration: 28,
};

// 0.75 added shader arguments to Actor, ahead of its name, and made ScreenGameplay's PlayerInfo a vector
const LINUX_0_74_4: Layout = Layout {
    version: "0.74.4 linux",
    build_id: "e93139bdddc237108c8afa6956316def90b1993f",
    gamestate: 0xcded60,
    statsman: 0xce25a0,
    screen_stack: 0xce1bb0,
    actor_name: 40,
    sg_player_info: 22224,
    player_info_inline: true,
    player_loaded: 984,
    player_note_data: 1056,
    ..LINUX_0_75_1
};

const WINDOWS_0_74_4: Layout = Layout {
    version: "0.74.4 windows",
    build_id: "99a19d42afa241af8691ee4084966b4d4",
    gamestate: 0x13f6bc8,
    statsman: 0x13f9780,
    screen_stack: 0x13f90a8,
    actor_name: 40,
    sg_player_info: 21704,
    player_info_inline: true,
    player_loaded: 952,
    player_note_data: 1024,
    ..WINDOWS_0_75_1
};

// 0.74 grew GameState, Song and Steps ahead of the fields read; the same on both systems
const LINUX_0_72_3: Layout = shifted_0_72(LINUX_0_74_4);
const WINDOWS_0_72_3: Layout = shifted_0_72(WINDOWS_0_74_4);

const fn shifted_0_72(l: Layout) -> Layout {
    Layout {
        gs_cur_song: 384,
        gs_cur_steps: 408,
        gs_position: 424,
        gs_song_options: 496,
        gs_player_state: 608,
        gs_paused: 948,
        song_file: 72,
        song_group: 104,
        song_title: 144,
        song_artist: 208,
        steps_diff_by_rate: 432,
        steps_first_second: 480,
        steps_last_second: 484,
        steps_type: 488,
        steps_chartkey: 568,
        steps_difficulty: 792,
        steps_meter: 796,
        ps_num_cols: 2024,
        ..l
    }
}

// a build laid out as `like`, its globals [GAMESTATE, STATSMAN, g_ScreenStack] elsewhere
const fn old(like: &Layout, version: &'static str, build_id: &'static str, [gamestate, statsman, screen_stack]: [u64; 3]) -> Layout {
    Layout { version, build_id, gamestate, statsman, screen_stack, ..*like }
}

// older builds, newest first, as they differ from 0.75.1. Their Linux fields are read from each
// release's DWARF; their Windows fields are those laid out again with Microsoft's container sizes,
// a way that gives 0.75.1's exactly, and their Windows globals are where the code that uses a known
// build's globals points in theirs
pub static BUILDS: &[Layout] = &[
    LINUX_0_75_1,
    WINDOWS_0_75_1,
    old(&LINUX_0_75_1, "0.75.0 linux", "d40d75e3b0964c96a855b8b192d35838f54603ef", [0x14f0cd8, 0x14f37a0, 0x14f3040]),
    old(&WINDOWS_0_75_1, "0.75.0 windows", "8a18848f846c4fb4bcd241275fb455392", [0x2719870, 0x271cd00, 0x271c568]),
    LINUX_0_74_4,
    WINDOWS_0_74_4,
    old(&LINUX_0_74_4, "0.74.3 linux", "aa5d191d32ba7e8cae86d545fd1a48109303735c", [0xcb3ac0, 0xcb7300, 0xcb6910]),
    old(&WINDOWS_0_74_4, "0.74.3 windows", "ed4b5d9f3e094a68b3a84c6328023c6e4", [0x13cf778, 0x13d2330, 0x13d1c58]),
    old(&LINUX_0_74_4, "0.74.2 linux", "d22c8d60b41f0742a9ee62126d9b8d53d50da720", [0xcb2ac0, 0xcb6300, 0xcb5910]),
    old(&WINDOWS_0_74_4, "0.74.2 windows", "02910c4d8a274715b5a61ef86645baa44", [0x13cf778, 0x13d2330, 0x13d1c58]),
    old(&LINUX_0_74_4, "0.74.1 linux", "8a462d03cd733177438825c74076c262b0002934", [0xcb3ac0, 0xcb7300, 0xcb6910]),
    old(&WINDOWS_0_74_4, "0.74.1 windows", "9ed958ef8df543b28fa3d6385b25399f4", [0x13d0978, 0x13d3530, 0x13d2e58]),
    old(&LINUX_0_74_4, "0.74.0 linux", "ad7145e075140aa11fdf33d8b88b40196b168c35", [0xcb4ac0, 0xcb8300, 0xcb7910]),
    old(&WINDOWS_0_74_4, "0.74.0 windows", "2311012bd6c2480cb5744a373ad55c804", [0x13d2978, 0x13d5530, 0x13d4e58]),
    old(&LINUX_0_72_3, "0.72.3 linux", "d5bda6ca3010254afd67adde0425afae2dbe8ded", [0xbc3d60, 0xbc73e0, 0xbc6ab0]),
    old(&WINDOWS_0_72_3, "0.72.3 windows", "206b85d7e26446a38a677192fe9e0ffb4", [0x12a2a10, 0x12a5518, 0x12a4ee8]),
];

impl Layout {
    // "0.74.4" of "0.74.4 windows"
    pub fn number(&self) -> &'static str {
        self.version.split(' ').next().unwrap_or(self.version)
    }

    // the newest build for the same system, which a player on an older one is told to update to
    pub fn newest(&self) -> &'static str {
        BUILDS.iter().find(|b| b.msvc == self.msvc).map_or(self.number(), Layout::number)
    }
}

// a build there's no layout for, by the version it carries: git's description of its commit,
// "v0.75.1-0-g2d70614", built into every Etterna. The first one in the file is Etterna's own
pub struct Release {
    pub number: String,
    pub version: (u32, u32, u32),
    // commits past the release's tag: 0 for a release, more for a nightly
    pub commits: u32,
}

// read through in pieces once per executable: Linux builds are a few hundred MB
pub fn release_in(exe: &std::path::Path) -> Option<Release> {
    use std::io::Read;
    const CHUNK: usize = 8 << 20;
    const OVERLAP: usize = 64;
    let mut f = std::fs::File::open(exe).ok()?;
    let mut buf = vec![0u8; CHUNK + OVERLAP];
    let mut kept = 0;
    loop {
        let n = f.read(&mut buf[kept..]).ok()?;
        if n == 0 {
            return None;
        }
        let end = kept + n;
        for at in memchr::memmem::find_iter(&buf[..end], b"-g") {
            if let Some(r) = release_at(&buf[..end], at) {
                return Some(r);
            }
        }
        let keep = OVERLAP.min(end);
        buf.copy_within(end - keep..end, 0);
        kept = keep;
    }
}

// "v<major>.<minor>.<patch>-<commits>" just before `dash`, and a short hash after it
fn release_at(b: &[u8], dash: usize) -> Option<Release> {
    let hash = b.get(dash + 2..dash + 9)?;
    if !hash.iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    let start = dash.saturating_sub(24);
    let v = start + b[start..dash].iter().rposition(|&c| c == b'v')?;
    let text = std::str::from_utf8(&b[v + 1..dash]).ok()?;
    let (number, commits) = text.rsplit_once('-')?;
    let mut parts = number.split('.').map(|p| p.parse::<u32>().ok());
    let version = (parts.next()??, parts.next()??, parts.next()??);
    if parts.next().is_some() || version.0 != 0 {
        return None;
    }
    Some(Release { number: number.to_string(), version, commits: commits.parse().ok()? })
}

// where an unread release stands against the builds there are layouts for on this system
#[derive(Debug, PartialEq)]
pub enum Standing {
    Newer,
    Older,
    // a nightly, or one built by hand
    Unofficial,
}

pub fn standing(r: &Release, msvc: bool) -> Standing {
    let known = || BUILDS.iter().filter(|b| b.msvc == msvc).filter_map(|b| parse(b.number()));
    if known().max().is_some_and(|newest| r.version > newest) {
        Standing::Newer
    } else if r.commits == 0 && known().min().is_some_and(|oldest| r.version < oldest) {
        Standing::Older
    } else {
        Standing::Unofficial
    }
}

fn parse(n: &str) -> Option<(u32, u32, u32)> {
    let mut p = n.split('.').map(|x| x.parse().ok());
    Some((p.next()??, p.next()??, p.next()??))
}

#[cfg(test)]
mod tests {
    use super::BUILDS;

    #[test]
    fn every_build_is_told_apart_and_pointed_at_the_newest() {
        let mut ids: Vec<&str> = BUILDS.iter().map(|b| b.build_id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), BUILDS.len());
        for b in BUILDS {
            assert_eq!(b.newest(), "0.75.1", "{}", b.version);
        }
        let old = BUILDS.iter().find(|b| b.version == "0.74.4 windows").unwrap();
        assert_eq!(old.number(), "0.74.4");
        assert!(old.player_info_inline && old.msvc);
    }

    #[test]
    fn an_unread_build_is_placed_by_its_version() {
        let release = |text: &str| {
            let at = memchr::memmem::find(text.as_bytes(), b"-g").unwrap();
            super::release_at(text.as_bytes(), at).unwrap()
        };
        let r = release("\0v0.75.1-0-g2d70614-dirty\0");
        assert_eq!((r.number.as_str(), r.commits), ("0.75.1", 0));
        use super::Standing::*;
        assert_eq!(super::standing(&release("\0v0.76.0-0-gabcdef1\0"), true), Newer);
        assert_eq!(super::standing(&release("\0v0.71.2-0-gabcdef1\0"), false), Older);
        assert_eq!(super::standing(&release("\0v0.75.1-12-gabcdef1\0"), true), Unofficial);
        assert_eq!(super::standing(&release("\0v0.71.2-3-gabcdef1\0"), true), Unofficial);
        assert!(super::release_at(b"x-gabcdef1", 1).is_none());
    }
}
