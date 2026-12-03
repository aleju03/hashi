// osu!'s mania keys in Etterna. Both osu!s keep keys by where they sit on the keyboard. Etterna on
// Windows does too, but on Linux it names a key by what it types in the X keyboard layout, so there
// each key is looked up in the layout Etterna will see.

use std::collections::BTreeMap;
use std::path::Path;

// a key by its place on a US keyboard: Etterna's name for it there, and its Linux key code
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Key {
    pub us: &'static str,
    code: u8,
    // what it types depends on the layout
    printable: bool,
}

const fn k(us: &'static str, code: u8, printable: bool) -> Key {
    Key { us, code, printable }
}

const LETTERS: [(&str, u8); 26] = [
    ("a", 30), ("b", 48), ("c", 46), ("d", 32), ("e", 18), ("f", 33), ("g", 34), ("h", 35), ("i", 23), ("j", 36), ("k", 37), ("l", 38), ("m", 50),
    ("n", 49), ("o", 24), ("p", 25), ("q", 16), ("r", 19), ("s", 31), ("t", 20), ("u", 22), ("v", 47), ("w", 17), ("x", 45), ("y", 21), ("z", 44),
];
const DIGITS: [(&str, u8); 10] = [("0", 11), ("1", 2), ("2", 3), ("3", 4), ("4", 5), ("5", 6), ("6", 7), ("7", 8), ("8", 9), ("9", 10)];
const KEYPAD: [(&str, u8); 10] = [("KP 0", 82), ("KP 1", 79), ("KP 2", 80), ("KP 3", 81), ("KP 4", 75), ("KP 5", 76), ("KP 6", 77), ("KP 7", 71), ("KP 8", 72), ("KP 9", 73)];

fn letter(i: usize) -> Option<Key> {
    LETTERS.get(i).map(|&(n, c)| k(n, c, true))
}
fn digit(i: usize) -> Option<Key> {
    DIGITS.get(i).map(|&(n, c)| k(n, c, true))
}
fn keypad(i: usize) -> Option<Key> {
    KEYPAD.get(i).map(|&(n, c)| k(n, c, false))
}

const SPACE: Key = k("space", 57, false);
const TAB: Key = k("tab", 15, false);
const CAPS: Key = k("caps lock", 58, false);
const ENTER: Key = k("enter", 28, false);
const LEFT: Key = k("left", 105, false);
const RIGHT: Key = k("right", 106, false);
const UP: Key = k("up", 103, false);
const DOWN: Key = k("down", 108, false);
const LSHIFT: Key = k("left shift", 42, false);
const RSHIFT: Key = k("right shift", 54, false);
const LCTRL: Key = k("left ctrl", 29, false);
const RCTRL: Key = k("right ctrl", 97, false);
const LALT: Key = k("left alt", 56, false);
const RALT: Key = k("right alt", 100, false);

// osu!lazer's InputKey
pub(crate) fn lazer(v: i64) -> Option<Key> {
    let i = |from: i64| usize::try_from(v - from).ok();
    Some(match v {
        83..=108 => letter(i(83)?)?,
        109..=118 => digit(i(109)?)?,
        67..=76 => keypad(i(67)?)?,
        45 => UP,
        46 => DOWN,
        47 => LEFT,
        48 => RIGHT,
        49 => ENTER,
        51 => SPACE,
        52 => TAB,
        60 => CAPS,
        119 => k("`", 41, true),
        120 => k("-", 12, true),
        121 => k("=", 13, true),
        122 => k("[", 26, true),
        123 => k("]", 27, true),
        124 => k(";", 39, true),
        125 => k("'", 40, true),
        126 => k("comma", 51, true),
        127 => k("period", 52, true),
        128 => k("/", 53, true),
        129 => k("backslash", 43, true),
        _ => return None,
    })
}

// osu!stable's, the names of .NET's Keys
pub(crate) fn stable(name: &str) -> Option<Key> {
    let n = name.trim();
    if n.len() == 1 && n.as_bytes()[0].is_ascii_alphabetic() {
        return letter(usize::from(n.to_ascii_lowercase().as_bytes()[0] - b'a'));
    }
    if let Some(d) = n.strip_prefix('D').filter(|d| d.len() == 1).and_then(|d| d.parse::<usize>().ok()) {
        return digit(d);
    }
    if let Some(d) = n.strip_prefix("NumPad").and_then(|d| d.parse::<usize>().ok()) {
        return keypad(d);
    }
    Some(match n.to_ascii_lowercase().as_str() {
        "space" => SPACE,
        "tab" => TAB,
        "capital" | "capslock" => CAPS,
        "return" | "enter" => ENTER,
        "left" => LEFT,
        "right" => RIGHT,
        "up" => UP,
        "down" => DOWN,
        "lshiftkey" | "shiftkey" => LSHIFT,
        "rshiftkey" => RSHIFT,
        "lcontrolkey" | "controlkey" => LCTRL,
        "rcontrolkey" => RCTRL,
        "lmenu" | "menu" => LALT,
        "rmenu" => RALT,
        "oemtilde" | "oem3" => k("`", 41, true),
        "oemminus" => k("-", 12, true),
        "oemplus" => k("=", 13, true),
        "oemopenbrackets" | "oem4" => k("[", 26, true),
        "oemclosebrackets" | "oem6" => k("]", 27, true),
        "oemsemicolon" | "oem1" => k(";", 39, true),
        "oemquotes" | "oem7" => k("'", 40, true),
        "oemcomma" => k("comma", 51, true),
        "oemperiod" => k("period", 52, true),
        "oemquestion" | "oem2" => k("/", 53, true),
        "oempipe" | "oem5" => k("backslash", 43, true),
        _ => return None,
    })
}

// each keycount's keys in lazer, its first binding for each column
pub(crate) fn from_lazer(realm: &crate::realm::Realm) -> BTreeMap<usize, Vec<Option<Key>>> {
    let mut out: BTreeMap<usize, Vec<Option<Key>>> = BTreeMap::new();
    for (variant, action, combo) in crate::realm::mania_keys(realm).unwrap_or_default() {
        let (Ok(keys), Ok(col)) = (usize::try_from(variant), usize::try_from(action)) else { continue };
        if !(1..=10).contains(&keys) || col >= keys {
            continue;
        }
        // a combination isn't a key Etterna can take
        let key = combo.parse::<i64>().ok().and_then(lazer);
        let cols = out.entry(keys).or_insert_with(|| vec![None; keys]);
        if cols[col].is_none() {
            cols[col] = key;
        }
    }
    out
}

// stable's from its config: "ManiaLayouts4K = S C OemPeriod OemQuestion", and which of its layouts is
// picked when it keeps several
pub(crate) fn from_stable(cfg: &str) -> BTreeMap<usize, Vec<Option<Key>>> {
    let value = |key: &str| cfg.lines().find_map(|l| l.split_once('=').filter(|(k, _)| k.trim() == key).map(|(_, v)| v.trim().to_string()));
    let mut out = BTreeMap::new();
    for keys in 1..=10usize {
        let Some(layouts) = value(&format!("ManiaLayouts{keys}K")) else { continue };
        let picked = value(&format!("ManiaLayoutSelected{keys}K")).and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
        let all: Vec<&str> = layouts.split('|').collect();
        let names: Vec<&str> = all.get(picked).or(all.first()).map(|l| l.split_whitespace().collect()).unwrap_or_default();
        if names.len() == keys {
            out.insert(keys, names.iter().map(|n| stable(n)).collect());
        }
    }
    out
}

// Etterna's game for a keycount, and its buttons left to right
fn buttons(keys: usize) -> Option<(&'static str, Vec<String>)> {
    Some(match keys {
        4 => ("dance", vec!["Left", "Down", "Up", "Right"].into_iter().map(String::from).collect()),
        5 => ("pump", vec!["DownLeft", "UpLeft", "Center", "UpRight", "DownRight"].into_iter().map(String::from).collect()),
        7 => ("kb7", (1..=7).map(|i| format!("Key{i}")).collect()),
        9 => (
            "popn",
            ["Left White", "Left Yellow", "Left Green", "Left Blue", "Red", "Right Blue", "Right Green", "Right Yellow", "Right White"].into_iter().map(String::from).collect(),
        ),
        _ => return None,
    })
}

// what a key is called in this Etterna. None when it types something Etterna can't take, like ñ
pub(crate) trait Names {
    fn name(&self, key: Key) -> Option<String>;
    // what a key Etterna can't take types, to say why
    fn typed(&self, _key: Key) -> Option<String> {
        None
    }
}

pub(crate) struct Us;

impl Names for Us {
    fn name(&self, key: Key) -> Option<String> {
        Some(key.us.to_string())
    }
}

// the X server's keyboard map, the one Etterna reads keys through on Linux
#[cfg(target_os = "linux")]
pub(crate) struct X11 {
    first: u8,
    per: usize,
    syms: Vec<u32>,
}

#[cfg(target_os = "linux")]
impl X11 {
    pub(crate) fn read() -> Option<Self> {
        use x11rb::connection::Connection;
        use x11rb::protocol::xproto::ConnectionExt;
        let (conn, _) = x11rb::connect(None).ok()?;
        let setup = conn.setup();
        let (first, last) = (setup.min_keycode, setup.max_keycode);
        let map = conn.get_keyboard_mapping(first, last - first + 1).ok()?.reply().ok()?;
        Some(X11 { first, per: usize::from(map.keysyms_per_keycode), syms: map.keysyms })
    }
}

#[cfg(target_os = "linux")]
impl Names for X11 {
    fn name(&self, key: Key) -> Option<String> {
        if !key.printable {
            return Some(key.us.to_string());
        }
        x_name(self.sym(key)?)
    }

    fn typed(&self, key: Key) -> Option<String> {
        let c = char::from_u32(self.sym(key)?).filter(|c| !c.is_control())?;
        Some(c.to_string())
    }
}

#[cfg(target_os = "linux")]
impl X11 {
    fn sym(&self, key: Key) -> Option<u32> {
        // X's key codes are Linux's plus 8
        let at = usize::from((key.code + 8).checked_sub(self.first)?) * self.per;
        self.syms.get(at).copied()
    }
}

// Etterna's name for an X keysym: printable ASCII by its character, a few by a word, anything else
// isn't a key it reads
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn x_name(sym: u32) -> Option<String> {
    let c = char::from_u32(sym).filter(|c| c.is_ascii_graphic() || *c == ' ')?;
    Some(
        match c {
            '.' => "period",
            ',' => "comma",
            ':' => "colon",
            ' ' => "space",
            '\\' => "backslash",
            _ if c.is_ascii_uppercase() => return Some(c.to_ascii_lowercase().to_string()),
            _ => return Some(c.to_string()),
        }
        .to_string(),
    )
}

pub(crate) fn names() -> Box<dyn Names> {
    #[cfg(target_os = "linux")]
    if let Some(x) = X11::read() {
        return Box::new(x);
    }
    Box::new(Us)
}

// what came of a keycount's keys
#[derive(serde::Serialize, Debug, Default)]
pub(crate) struct Outcome {
    pub keys: usize,
    // the columns whose key Etterna can't take, counted from 1; those keep Etterna's
    pub kept: Vec<usize>,
    // what the first of those types on this keyboard, when it's known
    pub typed: Option<String>,
}

// writes each keycount's keys into Keymaps.ini in player 1's third slot, where Etterna's own key
// config puts them, and takes them off any other button. Etterna fills a button's empty third slot
// with its default key as it loads, which would leave both keys working
pub(crate) fn write(file: &Path, keys: &BTreeMap<usize, Vec<Option<Key>>>, names: &dyn Names) -> Result<Vec<Outcome>, String> {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    let mut sections = parse(&text);
    let mut out = vec![];
    for (&count, cols) in keys {
        let Some((game, buttons)) = buttons(count) else { continue };
        let mut done = Outcome { keys: count, kept: vec![], typed: None };
        let mut set: Vec<(String, String)> = vec![];
        for (i, (button, key)) in buttons.iter().zip(cols).enumerate() {
            match key.and_then(|k| names.name(k)) {
                Some(n) => set.push((format!("1_{button}"), format!("::Key_{n}"))),
                None => {
                    done.kept.push(i + 1);
                    if done.typed.is_none() {
                        done.typed = key.and_then(|k| names.typed(k));
                    }
                }
            }
        }
        let taken: Vec<String> = set.iter().map(|(_, v)| v.trim_start_matches(':').to_string()).collect();
        let lines = sections.entry(game.to_string()).or_default();
        for (k, v) in lines.iter_mut() {
            if set.iter().any(|(b, _)| b == k) {
                continue;
            }
            let mut slots: Vec<String> = v.split(':').map(|s| if taken.contains(&s.to_string()) { String::new() } else { s.to_string() }).collect();
            while slots.last().is_some_and(String::is_empty) {
                slots.pop();
            }
            *v = slots.join(":");
        }
        for (b, v) in set {
            match lines.iter_mut().find(|(k, _)| *k == b) {
                Some(line) => line.1 = v,
                None => lines.push((b, v)),
            }
        }
        out.push(done);
    }
    let mut text = String::new();
    for (name, lines) in &sections {
        text.push_str(&format!("[{name}]\n"));
        for (k, v) in lines {
            text.push_str(&format!("{k}={v}\n"));
        }
        text.push('\n');
    }
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    super::write_kept(file, &text)?;
    Ok(out)
}

fn parse(text: &str) -> BTreeMap<String, Vec<(String, String)>> {
    let mut out: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    let mut at: Option<String> = None;
    for l in text.lines() {
        let l = l.trim();
        if let Some(name) = l.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
            out.entry(name.to_string()).or_default();
            at = Some(name.to_string());
        } else if let (Some(s), Some((k, v))) = (&at, l.split_once('=')) {
            out.entry(s.clone()).or_default().push((k.to_string(), v.to_string()));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn osu_keys_are_read() {
        let keys: Vec<_> = [101, 85, 127, 128].into_iter().map(|v| lazer(v).map(|k| k.us)).collect();
        assert_eq!(keys, [Some("s"), Some("c"), Some("period"), Some("/")]);
        let cfg = "ManiaLayouts4K = S C OemPeriod OemQuestion\nManiaLayoutSelected4K = 0\nManiaLayouts7K = A S D Space K L OemSemicolon";
        let s = from_stable(cfg);
        assert_eq!(s[&4].iter().map(|k| k.map(|k| k.us)).collect::<Vec<_>>(), [Some("s"), Some("c"), Some("period"), Some("/")]);
        assert_eq!(s[&7][3], Some(SPACE));
    }

    #[test]
    fn x_names_match_etterna() {
        assert_eq!(x_name(u32::from('-')).as_deref(), Some("-"));
        assert_eq!(x_name(u32::from('.')).as_deref(), Some("period"));
        // ñ, and a dead key
        assert_eq!(x_name(0xf1), None);
        assert_eq!(x_name(0xfe51), None);
    }

    // a layout where the US slash key types "-", like Latin American Spanish
    struct Latam;
    impl Names for Latam {
        fn name(&self, key: Key) -> Option<String> {
            Some(if key.us == "/" { "-".into() } else { key.us.into() })
        }
    }

    #[test]
    fn keys_move_off_other_buttons() {
        let dir = std::env::temp_dir().join(format!("hashi-keys-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("Keymaps.ini");
        std::fs::write(&file, "[dance]\n1_Back=::Key_escape\n1_EffectDown=::Key_-\n1_Left=::Key_z\n1_Select=::Key_s\n2_Left=::Key_KP 4\n\n[kb7]\n1_Key1=::Key_s\n").unwrap();
        let keys = BTreeMap::from([(4, vec![lazer(101), lazer(85), lazer(127), lazer(128)])]);
        let done = write(&file, &keys, &Latam).unwrap();
        let t = std::fs::read_to_string(&file).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(done[0].kept.is_empty());
        assert!(t.contains("1_Left=::Key_s\n") && t.contains("1_Right=::Key_-\n") && t.contains("1_Up=::Key_period\n"), "{t}");
        assert!(t.contains("1_EffectDown=\n") && t.contains("1_Select=\n") && t.contains("1_Back=::Key_escape\n"), "{t}");
        // another game's keys are its own
        assert!(t.contains("[kb7]\n1_Key1=::Key_s\n"), "{t}");
    }
}
