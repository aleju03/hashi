// maps made here from Etterna charts, as songs of their own in Etterna's Songs/Hashi pack

use std::path::{Path, PathBuf};

const PACK: &str = "Hashi";
const MARKER: &str = "made by Hashi.txt";
// in the noteskin's folder, for its Lua to load new songs between songs
const SONGS_FILE: &str = "Hashi songs.txt";

pub(crate) enum Audio<'a> {
    File(&'a Path),
    Bytes(&'a str, &'a [u8]),
}

// the Etterna chart a map made here came from
pub(crate) struct Origin {
    pub chart: PathBuf,
    pub keys: usize,
    pub difficulty: &'static str,
    pub meter: i64,
}

// the map made here, an .osu of the chart's notes with the song `shift_ms` later, as an .ssc on the
// chart's own timing beside its song and background; a cut's plays stay here. returns the song's folder
pub(crate) fn add(origin: &Origin, osu: &str, shift_ms: f64, audio: Audio, background: Option<(String, Vec<u8>)>, cut: bool) -> Result<PathBuf, String> {
    add_in(&super::locate().ok_or("Etterna isn't installed here.")?, origin, osu, shift_ms, audio, background, cut)
}

fn add_in(root: &Path, origin: &Origin, osu: &str, shift_ms: f64, audio: Audio, background: Option<(String, Vec<u8>)>, cut: bool) -> Result<PathBuf, String> {
    let meta = |k: &str| crate::practice::general_value(osu, k).unwrap_or_default();
    let name: String = crate::practice::sanitize(&format!("{} - {} [{}]", meta("Artist"), meta("Title"), meta("Version"))).chars().take(120).collect();
    let dir = root.join("Songs").join(PACK).join(name.trim_end());
    if dir.is_dir() && !dir.join(MARKER).is_file() {
        return Err(format!("Etterna already has a song called “{}”.", meta("Version")));
    }
    let bad = |e: std::io::Error| format!("Couldn't write the song ({e}).");
    std::fs::create_dir_all(&dir).map_err(bad)?;
    let audio_name = match audio {
        Audio::File(path) => {
            let ext = path.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_else(|| "ogg".into());
            let name = format!("song.{ext}");
            std::fs::copy(path, dir.join(&name)).map_err(bad)?;
            name
        }
        Audio::Bytes(name, bytes) => {
            std::fs::write(dir.join(name), bytes).map_err(bad)?;
            name.to_string()
        }
    };
    let bg = match background {
        Some((n, bytes)) => {
            std::fs::write(dir.join(&n), bytes).map_err(bad)?;
            Some(n)
        }
        None => None,
    };
    let text = String::from_utf8_lossy(&crate::read_capped_sync(&origin.chart, crate::MAX_CHART_BYTES).map_err(|_| "Couldn't read the chart.")?).into_owned();
    let extension = origin.chart.extension().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
    let map = crate::beatmap::parse_chart(osu).map_err(|_| "Couldn't read the map made.")?;
    let notes: Vec<(usize, f64, Option<f64>)> = map.notes.iter().map(|n| (n.column, n.time - shift_ms, n.is_hold.then_some(n.end_time - shift_ms))).collect();
    let want = super::chart::Wanted { keys: origin.keys, difficulty: origin.difficulty, meter: origin.meter };
    let made = super::chart::Made { notes: &notes, shift_ms, version: &meta("Version"), music: &audio_name, background: bg.as_deref() };
    let ssc = super::chart::to_ssc(&text, &extension, &want, &made)?;
    // a song made again replaces the last: no other .sm left to load beside it
    for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().to_lowercase();
        if n.ends_with(".sm") || n.ends_with(".ssc") {
            let _ = std::fs::remove_file(e.path());
        }
    }
    std::fs::write(dir.join(format!("{}.ssc", name.trim_end())), ssc).map_err(bad)?;
    std::fs::write(dir.join(MARKER), if cut { "cut\n" } else { "edit\n" }).map_err(bad)?;
    let skin = super::noteskin_dir(root);
    if skin.is_dir() {
        let _ = std::fs::write(skin.join(SONGS_FILE), crate::now_ms().to_string());
    }
    Ok(dir)
}

// a chart in a song cut here, which is for practice
pub(crate) fn is_cut(chart: &Path) -> bool {
    chart.parent().and_then(|d| std::fs::read_to_string(d.join(MARKER)).ok()).is_some_and(|m| m.trim() == "cut")
}

// whether a running Etterna loads new songs by itself: only through the noteskin Hashi made, and
// only on a version its watcher runs on
pub(crate) fn loads_new(root: &Path) -> bool {
    super::noteskin_dir(root).join("NoteSkin.lua").is_file() && super::has_watcher()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cut_is_a_song_of_its_own() {
        let root = std::env::temp_dir().join(format!("hashi-ett-made-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let sm = "#TITLE:t;\n#ARTIST:a;\n#OFFSET:-0.5;\n#BPMS:0=120;\n#NOTES:\n     dance-single:\n     :\n     Hard:\n     9:\n     0,0,0,0,0:\n1000\n0100\n0010\n0001\n;\n";
        let chart = root.join("t.sm");
        std::fs::write(&chart, sm).unwrap();
        let origin = Origin { chart, keys: 4, difficulty: "Hard", meter: 9 };
        let want = super::super::chart::Wanted { keys: 4, difficulty: "Hard", meter: 9 };
        // the last two notes, the song a second later
        let osu = super::super::chart::to_osu(sm, "sm", &want).unwrap().replace("Version:Hard", "Version:Hard cut 0:00-0:02");
        let (head, notes) = osu.split_once("[HitObjects]\n").unwrap();
        let made = format!("{head}[HitObjects]\n{}", notes.lines().skip(2).take_while(|l| !l.is_empty()).map(|l| {
            let mut f: Vec<String> = l.split(',').map(String::from).collect();
            f[2] = (f[2].parse::<i64>().unwrap() + 1000).to_string();
            f.join(",") + "\n"
        }).collect::<String>());
        let dir = add_in(&root, &origin, &made, 1000.0, Audio::Bytes("hashi-cut.wav", b"RIFF"), Some(("bg.jpg".into(), vec![1, 2])), true).unwrap();
        assert_eq!(dir, root.join("Songs/Hashi/a - t [Hard cut 0_00-0_02]"));
        let file = dir.join("a - t [Hard cut 0_00-0_02].ssc");
        let back = std::fs::read_to_string(&file).unwrap();
        assert!(back.contains("#MUSIC:hashi-cut.wav;") && back.contains("#BACKGROUND:bg.jpg;") && back.contains("#DESCRIPTION:Hard cut 0 00-0 02;") && back.contains("#OFFSET:-1.500000;"), "{back}");
        let again = super::super::chart::to_osu(&back, "ssc", &super::super::chart::Wanted { keys: 4, difficulty: "Edit", meter: 9 }).unwrap();
        let notes = |o: &str| o.split("[HitObjects]").nth(1).unwrap().split("\n\n").next().unwrap().trim_end().to_string();
        assert_eq!(notes(&made), notes(&again));
        assert!(is_cut(&file));
        // made again, it replaces itself; a folder Hashi didn't make is left alone
        add_in(&root, &origin, &made, 1000.0, Audio::Bytes("hashi-cut.wav", b"RIFF"), None, true).unwrap();
        std::fs::remove_file(dir.join(MARKER)).unwrap();
        assert!(add_in(&root, &origin, &made, 1000.0, Audio::Bytes("hashi-cut.wav", b"RIFF"), None, true).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }
}
