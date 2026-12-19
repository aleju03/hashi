// Etterna's memory, read for what's selected and played. Etterna keeps everything behind a handful of
// global pointers (GAMESTATE, STATSMAN, ...), so a known build only needs where those sit and the
// field offsets below them, taken from the debug info its Linux release ships with

mod layout;
#[cfg(target_os = "linux")]
mod linux;
mod pe;
#[cfg(windows)]
mod windows;

pub use layout::{release_in, standing, Layout, Release, Standing, BUILDS};
#[cfg(target_os = "linux")]
pub use linux::{attach, AttachError, Process};
#[cfg(windows)]
pub use windows::{attach, AttachError, Process};

use serde::Serialize;

// the longest string or list a read will follow, so a torn pointer can't ask for gigabytes
const MAX_STRING: u64 = 4096;
const MAX_LIST: u64 = 1 << 20;

pub trait Memory {
    fn read(&self, addr: u64, buf: &mut [u8]) -> Option<()>;

    fn u64(&self, addr: u64) -> Option<u64> {
        let mut b = [0u8; 8];
        self.read(addr, &mut b)?;
        Some(u64::from_le_bytes(b))
    }

    fn u32(&self, addr: u64) -> Option<u32> {
        let mut b = [0u8; 4];
        self.read(addr, &mut b)?;
        Some(u32::from_le_bytes(b))
    }

    fn i32(&self, addr: u64) -> Option<i32> {
        self.u32(addr).map(|v| v as i32)
    }

    fn f32(&self, addr: u64) -> Option<f32> {
        self.u32(addr).map(f32::from_bits)
    }

    fn bool(&self, addr: u64) -> Option<bool> {
        let mut b = [0u8; 1];
        self.read(addr, &mut b)?;
        Some(b[0] != 0)
    }

    // libstdc++'s std::string: { char* data; size_t len; union { buf[16]; cap } }
    fn string(&self, addr: u64) -> Option<String> {
        let data = self.u64(addr)?;
        let len = self.u64(addr + 8)?;
        if len > MAX_STRING {
            return None;
        }
        let mut buf = vec![0u8; len as usize];
        self.read(data, &mut buf)?;
        Some(String::from_utf8_lossy(&buf).into_owned())
    }

    // Microsoft's std::string: { union { buf[16]; char* data }; size_t len; size_t cap }, the text
    // in place while it fits the buffer
    fn string_msvc(&self, addr: u64) -> Option<String> {
        let len = self.u64(addr + 16)?;
        let cap = self.u64(addr + 24)?;
        if len > MAX_STRING || len > cap {
            return None;
        }
        let data = if cap < 16 { addr } else { self.u64(addr)? };
        let mut buf = vec![0u8; len as usize];
        self.read(data, &mut buf)?;
        Some(String::from_utf8_lossy(&buf).into_owned())
    }

    // std::vector: { T* begin; T* end; T* cap }, the same on every standard library
    fn vec_span(&self, addr: u64, elem: u64) -> Option<(u64, u64)> {
        let begin = self.u64(addr)?;
        let end = self.u64(addr + 8)?;
        if end < begin || (end - begin) % elem != 0 || (end - begin) / elem > MAX_LIST {
            return None;
        }
        Some((begin, (end - begin) / elem))
    }

    fn vec_bytes(&self, addr: u64, elem: u64, from: u64) -> Option<(u64, Vec<u8>)> {
        let (begin, len) = self.vec_span(addr, elem)?;
        let from = from.min(len);
        let mut buf = vec![0u8; ((len - from) * elem) as usize];
        self.read(begin + from * elem, &mut buf)?;
        Some((len, buf))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Snapshot {
    pub screen: String,
    pub song: Option<Song>,
    pub chart: Option<Chart>,
    // the rate picked at song select, and the one a play runs at
    pub rate: f32,
    pub play_rate: f32,
    pub paused: bool,
    pub music_seconds: f32,
    pub speed: Speed,
    pub play: Play,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Song {
    pub dir: String,
    pub file: String,
    pub pack: String,
    pub title: String,
    pub artist: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Chart {
    pub key: String,
    pub steps_type: u32,
    pub keys: Option<u32>,
    pub difficulty: u32,
    pub meter: i32,
    pub first_second: f32,
    pub last_second: f32,
    // Overall, Stream, Jumpstream, Handstream, Stamina, JackSpeed, Chordjack, Technical
    pub msd: Option<[f32; 8]>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub enum Speed {
    X(f32),
    C(f32),
    M(f32),
}

#[derive(Debug, Clone, PartialEq, Serialize, Default)]
pub struct Play {
    pub failed: bool,
    pub used_autoplay: bool,
    pub wife_points: f32,
    pub wife_max: f32,
    // the judge the play runs at, J4 being 1; 0 until gameplay has loaded
    pub timing_scale: f32,
    // W1..W5, Miss
    pub judgements: [i32; 6],
    pub holds_held: i32,
    pub holds_let_go: i32,
    pub holds_missed: i32,
    pub combo: u32,
    pub max_combo: u32,
    pub health: u32,
    pub columns: u32,
    pub notes_judged: u64,
    pub inputs: u64,
}

// one judged note: its row in the chart, its column, and how far off it was hit (ms, early < 0).
// misses have offset None
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Judged {
    pub row: i32,
    pub column: i32,
    pub offset_ms: Option<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Input {
    pub press: bool,
    pub column: i32,
    pub song_seconds: f32,
    // the nearest note's row, -1 for none, and the seconds from it, late > 0
    pub nearest_row: i32,
    pub nearest_offset: f32,
}

pub fn keys_of(steps_type: u32) -> Option<u32> {
    Some(match steps_type {
        0 => 4,  // dance-single
        1 => 8,  // dance-double
        2 => 6,  // dance-solo
        3 => 3,  // dance-threepanel
        4 => 5,  // pump-single
        5 => 6,  // pump-halfdouble
        6 => 10, // pump-double
        7 => 7,  // kb7-single
        19 => 9, // popn-nine
        _ => return None,
    })
}

pub struct Reader<'a, M: Memory> {
    pub mem: &'a M,
    pub base: u64,
    pub layout: &'static Layout,
}

impl<M: Memory> Reader<'_, M> {
    fn text(&self, addr: u64) -> Option<String> {
        if self.layout.msvc {
            self.mem.string_msvc(addr)
        } else {
            self.mem.string(addr)
        }
    }

    fn global(&self, rva: u64) -> Option<u64> {
        self.mem.u64(self.base + rva).filter(|&p| p != 0)
    }

    pub fn snapshot(&self) -> Option<Snapshot> {
        let l = self.layout;
        let gs = self.global(l.gamestate)?;
        let stats = self.global(l.statsman)?;
        let player_state = self.mem.u64(gs + l.gs_player_state).filter(|&p| p != 0)?;
        let options = player_state + l.ps_player_options;

        let song = self.mem.u64(gs + l.gs_cur_song + 8).filter(|&p| p != 0);
        let steps = self.mem.u64(gs + l.gs_cur_steps + 8).filter(|&p| p != 0);
        let rate = self.mem.f32(gs + l.gs_song_options + l.song_options_rate)?;
        let play_rate = self.mem.f32(gs + l.gs_song_options + 3 * l.song_options_size + l.song_options_rate)?;

        Some(Snapshot {
            screen: self.screen().unwrap_or_default(),
            song: song.and_then(|s| self.song(s)),
            chart: steps.and_then(|s| self.chart(s, rate)),
            rate,
            play_rate,
            paused: self.mem.bool(gs + l.gs_paused)?,
            music_seconds: self.mem.f32(gs + l.gs_position + l.position_music_seconds)?,
            speed: self.speed(options)?,
            play: self.play(stats + l.stats_cur_stage, player_state)?,
        })
    }

    // the screen on top: the last of ScreenManager's stack, by its actor's name
    fn screen(&self) -> Option<String> {
        let l = self.layout;
        let (begin, len) = self.mem.vec_span(self.base + l.screen_stack, l.loaded_screen_size)?;
        let top = self.mem.u64(begin + (len.checked_sub(1)?) * l.loaded_screen_size)?;
        self.text(top + l.actor_name)
    }

    fn song(&self, song: u64) -> Option<Song> {
        let l = self.layout;
        Some(Song {
            dir: self.text(song + l.song_dir)?,
            file: self.text(song + l.song_file)?,
            pack: self.text(song + l.song_group)?,
            title: self.text(song + l.song_title)?,
            artist: self.text(song + l.song_artist)?,
        })
    }

    fn chart(&self, steps: u64, rate: f32) -> Option<Chart> {
        let l = self.layout;
        let steps_type = self.mem.u32(steps + l.steps_type)?;
        Some(Chart {
            key: self.text(steps + l.steps_chartkey)?,
            steps_type,
            keys: keys_of(steps_type),
            difficulty: self.mem.u32(steps + l.steps_difficulty)?,
            meter: self.mem.i32(steps + l.steps_meter)?,
            first_second: self.mem.f32(steps + l.steps_first_second)?,
            last_second: self.mem.f32(steps + l.steps_last_second)?,
            msd: self.msd(steps + l.steps_diff_by_rate, rate),
        })
    }

    // the MSD Etterna stored for rates 0.7 to 2.0 in tenths, eased between two of them as
    // Steps::GetMSD does
    fn msd(&self, diff_by_rate: u64, rate: f32) -> Option<[f32; 8]> {
        let (begin, len) = self.mem.vec_span(diff_by_rate, 24)?;
        if len == 0 {
            return None;
        }
        let at = |i: u64| -> Option<[f32; 8]> {
            let (n, bytes) = self.mem.vec_bytes(begin + i * 24, 4, 0)?;
            if n < 8 {
                return None;
            }
            let mut out = [0f32; 8];
            for (k, v) in out.iter_mut().enumerate() {
                *v = f32::from_le_bytes(bytes[k * 4..k * 4 + 4].try_into().ok()?);
            }
            Some(out)
        };
        let pos = (rate * 10.0 - 7.0).clamp(0.0, (len - 1) as f32);
        let lo = pos.floor() as u64;
        let hi = (lo + 1).min(len - 1);
        let (a, b) = (at(lo)?, at(hi)?);
        let t = pos - lo as f32;
        Some(std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t))
    }

    // what PlayerOptions::GetSavedPrefsString writes: a CMod when m_fTimeSpacing is set, an MMod
    // when m_fMaxScrollBPM is, else an XMod. read at the Preferred level, the one song select sets
    fn speed(&self, options: u64) -> Option<Speed> {
        let l = self.layout;
        Some(if self.mem.f32(options + l.po_time_spacing)? != 0.0 {
            Speed::C(self.mem.f32(options + l.po_scroll_bpm)?)
        } else if self.mem.f32(options + l.po_max_scroll_bpm)? != 0.0 {
            Speed::M(self.mem.f32(options + l.po_max_scroll_bpm)?)
        } else {
            Speed::X(self.mem.f32(options + l.po_scroll_speed)?)
        })
    }

    fn play(&self, stage: u64, player_state: u64) -> Option<Play> {
        let l = self.layout;
        let pss = stage + l.stage_player;
        let tns = |i: u64| self.mem.i32(pss + l.pss_tap_note_scores + i * 4);
        let hns = |i: u64| self.mem.i32(pss + l.pss_hold_note_scores + i * 4);
        Some(Play {
            failed: self.mem.bool(pss + l.pss_failed)?,
            used_autoplay: self.mem.bool(stage + l.stage_used_autoplay)?,
            wife_points: self.mem.f32(pss + l.pss_cur_wife)?,
            wife_max: self.mem.f32(pss + l.pss_max_wife)?,
            timing_scale: self.mem.f32(pss + l.pss_timing_scale)?,
            judgements: [tns(9)?, tns(8)?, tns(7)?, tns(6)?, tns(5)?, tns(4)?],
            holds_held: hns(2)?,
            holds_let_go: hns(1)?,
            holds_missed: hns(3)?,
            combo: self.mem.u32(pss + l.pss_cur_combo)?,
            max_combo: self.mem.u32(pss + l.pss_max_combo)?,
            health: self.mem.u32(player_state + l.ps_health_state)?,
            columns: self.mem.u32(player_state + l.ps_num_cols)?,
            notes_judged: self.mem.vec_span(pss + l.pss_offsets, 4)?.1,
            inputs: self.mem.vec_span(pss + l.pss_input_data, l.input_event_size)?.1,
        })
    }

    // the notes judged since the first `from`, in order; the four lists grow together
    // the notes the player is playing, per track (row, TapNoteType, length in rows), once gameplay
    // has loaded them with the modifiers applied
    pub fn played_notes(&self) -> Option<Vec<Vec<(i32, u32, i32)>>> {
        let l = self.layout;
        let (begin, len) = self.mem.vec_span(self.base + l.screen_stack, l.loaded_screen_size)?;
        let screen = self.mem.u64(begin + (len.checked_sub(1)?) * l.loaded_screen_size)?;
        if !self.text(screen + l.actor_name)?.contains("Gameplay") {
            return None;
        }
        let info = if l.player_info_inline {
            screen + l.sg_player_info
        } else {
            let (infos, n) = self.mem.vec_span(screen + l.sg_player_info, l.player_info_size)?;
            if n == 0 {
                return None;
            }
            infos
        };
        let player = self.mem.u64(info + l.pi_player).filter(|&p| p != 0)?;
        if !self.mem.bool(player + l.player_loaded)? {
            return None;
        }
        let notes = self.mem.u64(player + l.player_note_data).filter(|&p| p != 0)?;
        // a std::map per track. libstdc++'s is 48 bytes, the root at 16 and the count at 40; a node is
        // { colour, parent, left, right } then the int key, the TapNote at 36, and no child is 0.
        // Microsoft's is { head, count }, the root the head's parent; a node is { left, parent, right,
        // colour, is_nil } then the key at 28 and the TapNote at 32, and no child is the head
        let (map_size, left, right, key) = if l.msvc { (16, 0, 16, 28) } else { (48, 16, 24, 32) };
        let (tracks, count) = self.mem.vec_span(notes, map_size)?;
        if count == 0 || count > 32 {
            return None;
        }
        let mut out = vec![];
        for t in 0..count {
            let map = tracks + t * map_size;
            let (head, size, root) = if l.msvc {
                let head = self.mem.u64(map)?;
                (head, self.mem.u64(map + 8)?, self.mem.u64(head + 8)?)
            } else {
                (0, self.mem.u64(map + 40)?, self.mem.u64(map + 16)?)
            };
            if size > 1 << 20 {
                return None;
            }
            let mut track = Vec::with_capacity(size as usize);
            let mut stack = vec![root];
            while let Some(node) = stack.pop() {
                if node == 0 || node == head {
                    continue;
                }
                if track.len() as u64 >= size {
                    return None;
                }
                let mut b = [0u8; 72];
                self.mem.read(node, &mut b)?;
                let word = |at: usize| u64::from_le_bytes(b[at..at + 8].try_into().unwrap_or_default());
                let int = |at: usize| i32::from_le_bytes(b[at..at + 4].try_into().unwrap_or_default());
                stack.push(word(left));
                stack.push(word(right));
                track.push((int(key), int(key + 4) as u32, int(key + 4 + l.tap_note_duration as usize)));
            }
            if track.len() as u64 != size {
                return None;
            }
            track.sort_unstable();
            out.push(track);
        }
        Some(out)
    }

    pub fn judged_since(&self, from: u64) -> Option<(u64, Vec<Judged>)> {
        let l = self.layout;
        let pss = self.global(l.statsman)? + l.stats_cur_stage + l.stage_player;
        let (n, offsets) = self.mem.vec_bytes(pss + l.pss_offsets, 4, from)?;
        let (_, rows) = self.mem.vec_bytes(pss + l.pss_rows, 4, from)?;
        let (_, tracks) = self.mem.vec_bytes(pss + l.pss_tracks, 4, from)?;
        let count = (offsets.len() / 4).min(rows.len() / 4).min(tracks.len() / 4);
        let word = |b: &[u8], i: usize| u32::from_le_bytes(b[i * 4..i * 4 + 4].try_into().unwrap());
        let out = (0..count)
            .map(|i| {
                let off = f32::from_bits(word(&offsets, i));
                Judged {
                    row: word(&rows, i) as i32,
                    column: word(&tracks, i) as i32,
                    // stored in seconds, late > 0; a miss keeps TapNoteResult's default of 1s
                    offset_ms: (off.abs() < 0.9).then_some(off * 1000.0),
                }
            })
            .collect();
        Some((n, out))
    }

    pub fn inputs_since(&self, from: u64) -> Option<(u64, Vec<Input>)> {
        let l = self.layout;
        let pss = self.global(l.statsman)? + l.stats_cur_stage + l.stage_player;
        let size = l.input_event_size;
        let (n, bytes) = self.mem.vec_bytes(pss + l.pss_input_data, size, from)?;
        let out = bytes
            .chunks_exact(size as usize)
            .map(|e| Input {
                press: e[0] != 0,
                column: i32::from_le_bytes(e[4..8].try_into().unwrap()),
                song_seconds: f32::from_le_bytes(e[8..12].try_into().unwrap()),
                nearest_row: i32::from_le_bytes(e[12..16].try_into().unwrap()),
                nearest_offset: f32::from_le_bytes(e[16..20].try_into().unwrap()),
            })
            .collect();
        Some((n, out))
    }
}

#[cfg(test)]
mod remote {
    // reads an Etterna that another program has the memory of, one read per request over a local
    // socket: { addr u64, len u64 } back as 1 and the bytes, or 0. For checking a build's layout
    // from a machine that isn't running it natively (Windows Etterna under Wine, say)
    use super::*;
    use std::io::{Read, Write};

    struct Remote(std::cell::RefCell<std::net::TcpStream>);

    impl Memory for Remote {
        fn read(&self, addr: u64, buf: &mut [u8]) -> Option<()> {
            let mut s = self.0.borrow_mut();
            let mut req = addr.to_le_bytes().to_vec();
            req.extend_from_slice(&(buf.len() as u64).to_le_bytes());
            s.write_all(&req).ok()?;
            let mut ok = [0u8];
            s.read_exact(&mut ok).ok()?;
            if ok[0] != 1 {
                return None;
            }
            s.read_exact(buf).ok()
        }
    }

    // HASHI_ETTERNA_AT: the socket's address, HASHI_ETTERNA_BASE: where the executable sits (hex),
    // HASHI_ETTERNA_BUILD: the layout's version
    #[test]
    #[ignore]
    fn reads_a_remote_etterna() {
        let at = std::env::var("HASHI_ETTERNA_AT").unwrap();
        let base = u64::from_str_radix(std::env::var("HASHI_ETTERNA_BASE").unwrap().trim_start_matches("0x"), 16).unwrap();
        let build = std::env::var("HASHI_ETTERNA_BUILD").unwrap();
        let layout = BUILDS.iter().find(|b| b.version == build).unwrap();
        let mem = Remote(std::cell::RefCell::new(std::net::TcpStream::connect(at).unwrap()));
        let r = Reader { mem: &mem, base, layout };
        println!("{:#?}", r.snapshot());
        let notes = r.played_notes();
        println!("played: {:?}", notes.as_ref().map(|t| t.iter().map(|n| (n.len(), n.first().copied(), n.iter().filter(|x| x.1 == 2).count())).collect::<Vec<_>>()));
        println!("judged: {:?}", r.judged_since(0).map(|(n, l)| (n, l.into_iter().take(3).collect::<Vec<_>>())));
        println!("inputs: {:?}", r.inputs_since(0).map(|(n, l)| (n, l.into_iter().take(3).collect::<Vec<_>>())));
    }
}
