// An osu!mania skin as an Etterna noteskin, for every keycount Etterna plays. Etterna gives each
// column a fixed width (64 for 4K and 7K) and draws a texture at its own size, so every piece is
// redrawn at the size it has in the skin, in Etterna's units, at twice the pixels ("doubleres").
// The pieces are laid out for downscroll, osu!'s default, with the receptor where the skin's hit
// position is, and mirrored for upscroll as osu! mirrors the whole stage: NoteSkin.lua picks each
// column's art by keycount and lines it up, the way up Etterna is playing.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use super::canvas::{Canvas, Draw, Texture};
use super::edit;
use super::load::{self, Asset, Profile};
use super::{defaults, s_position, HINT_SCALE, LAZER_BODY_SPAN, UNIT};
use tiny_skia::BlendMode;

// keycount, Etterna's game for it and that game's column spacing (GameManager.cpp)
const GAMES: [(usize, f64); 8] = [(3, 64.0), (4, 64.0), (5, 48.0), (6, 64.0), (7, 64.0), (8, 64.0), (9, 32.0), (10, 48.0)];
const MARKER: &str = "made by Hashi.txt";

pub(crate) struct Converted {
    pub dir: PathBuf,
    pub name: String,
    pub judgements: Option<PathBuf>,
    // Rebirth's Receptor Size, in percent
    pub receptor_size: f64,
    pub layouts: Vec<Layout>,
}

// where the theme puts things for a keycount, in the 480ths of the player around its middle
pub(crate) struct Layout {
    pub keys: usize,
    pub notefield_x: f64,
    pub notefield_y: f64,
    pub spacing: f64,
    pub judgement_y: f64,
    pub judgement_zoom: f64,
    pub combo_y: f64,
    // the noteskin draws the combo in the skin's digits, so the theme's stays hidden
    pub own_combo: bool,
    // played upscroll: Etterna without Reverse
    pub up: bool,
}

// `skin` is the osu! skin's folder, `etterna` Etterna's own (the one with NoteSkins and Assets)
// `edits`: the skin page's edits by keymode, made for Etterna only and drawn in on the way
// `up`: the game's own scroll direction where it has one (lazer's), else the skin's UpsideDown
pub(crate) fn convert(skin: &Path, etterna: &Path, name: &str, edits: &std::collections::BTreeMap<usize, String>, up: Option<bool>) -> Result<Converted, String> {
    let folder = NOTESKIN.to_string();
    let dir = etterna.join("NoteSkins").join("global").join(&folder);
    // never over a noteskin someone else made
    if dir.is_dir() && !dir.join(MARKER).is_file() {
        return Err(format!("Etterna already has a noteskin called {folder}."));
    }
    let part = dir.with_extension("part");
    let _ = std::fs::remove_dir_all(&part);
    std::fs::create_dir_all(&part).map_err(|e| e.to_string())?;

    let opened = load::Skin::open_as_drawn(skin);
    let sources: edit::Sources = Default::default();
    let import = |keys: usize| -> Result<(load::Settings, Profile), String> {
        let (settings, own) = load::import_from(&opened, keys)?;
        Ok(match edits.get(&keys) {
            Some(e) => (settings, edit::apply(&own, &edit::Edits::parse(e), keys, &opened, &sources, true).0),
            None => (settings, own),
        })
    };
    let version = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0).to_string();
    let mut lua = Lua { version: version.clone(), ..Lua::default() };
    let mut judgements = None;
    // Etterna has one notefield size for every keycount (the theme's Receptor Size), taken from 4K:
    // a column and its gap there fill Etterna's 64. Other keycounts get their gaps from the theme's
    // column spacing
    let zoom = {
        let (_, own) = import(4)?;
        pitch(&defaults::fill(&own, 4), 4) / 64.0
    };
    let mut layouts = vec![];
    for (keys, spacing) in GAMES {
        let (settings, own) = import(keys)?;
        let p = defaults::fill(&own, keys);
        let up = up.unwrap_or(settings.upscroll);
        if keys == 4 {
            lua.up = up;
        }
        let hit = s_position(p.hit_position, settings.hit_position) * UNIT;
        let units = 1.0 / zoom;
        for col in 0..keys {
            column(&part, &p, keys, col, hit, units, &mut lua)?;
        }
        sides(&part, &p, keys, hit, units, &mut lua)?;
        if let Some(off) = shifts(&p, keys, units) {
            let list: Vec<String> = off.iter().map(|o| format!("{o:.3}")).collect();
            let _ = writeln!(lua.shifts, "    [{keys}] = {{ {} }},", list.join(", "));
        }
        if keys == 4 {
            judgements = sheet(&p);
        }
        // upscroll mirrors it all: the receptors 164 above the middle, 76 from the top
        let mirror = |y: f64| if up { -y } else { y };
        let notefield_y = mirror(76.0 - hit);
        let own_combo = combo(&part, &p, &settings, keys, zoom, 76.0 - hit, &mut lua)?;
        let from_top = |own: Option<f64>, fallback: f64| 480.0 - s_position(own, fallback) * UNIT;
        let gap = pitch(&p, keys) / zoom - spacing;
        layouts.push(Layout {
            keys,
            // the receptors sit 164 below the middle in downscroll, 76 from the bottom. Rebirth means to
            // flip this for downscroll but its check is out of scope there, so down is always plus
            notefield_y,
            // Rebirth spreads even keycounts half a gap to the left, put back here
            notefield_x: if keys % 2 == 0 { gap * zoom / 2.0 } else { 0.0 },
            spacing: gap,
            judgement_y: mirror(from_top(p.score_position, settings.score_position) - 240.0),
            // at rest a judgement is 0.7 of its art in osu!'s 768ths
            judgement_zoom: UNIT * 0.7,
            combo_y: mirror(from_top(p.combo_position, settings.combo_position) - 240.0),
            own_combo,
            up,
        });
    }
    std::fs::write(part.join("NoteSkin.lua"), lua.script()).map_err(|e| e.to_string())?;
    // the body's offsets go by the end on top: with Reverse that's the tail, without it the head. One
    // metrics file for every game, so 4K's way up decides
    let (short, under) = (lua.body_short.round() as i64, lua.body_under_head.round() as i64);
    let (start, stop) = if lua.up { (under, -short) } else { (short, -under) };
    std::fs::write(part.join("metrics.ini"), METRICS.replace("--START--", &start.to_string()).replace("--STOP--", &stop.to_string())).map_err(|e| e.to_string())?;
    let mut empty = Canvas::new(2, 2);
    empty.pixmap.fill(tiny_skia::Color::TRANSPARENT);
    std::fs::write(part.join(format!("Hashi Blank {version}.png")), empty.pixmap.encode_png().map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    std::fs::write(part.join("Hashi watcher.lua"), WATCHER).map_err(|e| e.to_string())?;
    std::fs::write(part.join(ART), &version).map_err(|e| e.to_string())?;
    std::fs::write(part.join(MARKER), format!("from the osu! skin {name}\n")).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::rename(&part, &dir).map_err(|e| e.to_string())?;

    let judgements = match judgements {
        Some(png) => {
            let file = etterna.join("Assets").join("Judgments").join(format!("{folder} 1x6 (doubleres).png"));
            std::fs::create_dir_all(file.parent().unwrap_or(etterna)).map_err(|e| e.to_string())?;
            std::fs::write(&file, png).map_err(|e| e.to_string())?;
            Some(file)
        }
        None => None,
    };
    Ok(Converted { dir, name: folder, judgements, receptor_size: zoom * 100.0, layouts })
}

// every skin goes into the one noteskin: Etterna only lists noteskins it found as it started, so a
// skin swapped into this one needs no restart
pub(crate) const NOTESKIN: &str = "Hashi";

// each column's middle from the first's, in the skin's 480ths, with its own width and gaps
fn middles(p: &Profile, keys: usize) -> Vec<f64> {
    let width = |c: usize| p.column_widths.get(c).copied().unwrap_or(p.column_width).max(8.0);
    let gap = |c: usize| if p.column_spacings.is_empty() { p.column_spacing } else { p.column_spacings.get(c).copied().unwrap_or(0.0) }.max(0.0);
    let mut out = vec![0.0];
    for c in 1..keys {
        let last = out[c - 1];
        out.push(last + width(c - 1) / 2.0 + gap(c - 1) + width(c) / 2.0);
    }
    out
}

// how far each column sits from where Etterna's even spacing puts it, in Etterna's units, the stage
// kept centred: a skin with a gap only in the middle, or columns of their own widths. None when even
fn shifts(p: &Profile, keys: usize, units: f64) -> Option<Vec<f64>> {
    let m = middles(p, keys);
    let even = pitch(p, keys);
    let mut off: Vec<f64> = m.iter().enumerate().map(|(i, x)| (x - i as f64 * even) * units).collect();
    let centre = (off[0] + off[keys - 1]) / 2.0;
    for o in &mut off {
        *o -= centre;
    }
    off.iter().any(|o| o.abs() > 0.05).then_some(off)
}

// a column and the gap after it, in the skin's 480ths: what Etterna's spacing stands for
fn pitch(p: &Profile, keys: usize) -> f64 {
    let width = p.column_widths.first().copied().unwrap_or(p.column_width).max(8.0);
    let gap = if p.column_spacings.is_empty() { p.column_spacing } else { p.column_spacings.first().copied().unwrap_or(0.0) };
    if keys > 1 { width + gap.max(0.0) } else { width }
}

#[derive(Default)]
struct Lua {
    // in every file's name, so Etterna loads art it already has cached under the old names afresh
    version: String,
    // "4K1 Tap Note" and the like, the files written
    have: Vec<String>,
    // per column: how far below the receptor the key art's bottom and the column light's bottom
    // sit, and the column's width, in Etterna's units
    columns: Vec<(String, [f64; 3])>,
    backgrounds: Vec<(String, [f64; 4])>,
    // how far the 4K body stops short of the tail to fit its cap, Etterna's one setting for it
    body_short: f64,
    // and how far it stops short of the head's line, so it starts under the head's middle as in osu!
    body_under_head: f64,
    // per keycount, the skin's combo where osu! draws it, from the first column's receptor
    combos: String,
    // per keycount, the stage's side and bottom art from the last column: which, and its left edge and
    // bottom from that column's receptor
    sides: String,
    // 4K is played upscroll
    up: bool,
    // per keycount, each column's shift from Etterna's even spacing, where the skin's aren't even
    shifts: String,
}

impl Lua {
    fn script(&self) -> String {
        let mut have = String::new();
        for h in &self.have {
            let _ = writeln!(have, "    [\"{h}\"] = true,");
        }
        let mut columns = String::new();
        for (c, [gap, light, width]) in &self.columns {
            let _ = writeln!(columns, "    [\"{c}\"] = {{ gap = {gap:.3}, light = {light:.3}, width = {width:.3} }},");
        }
        let mut backgrounds = String::new();
        for (c, [r, g, b, a]) in &self.backgrounds {
            let _ = writeln!(backgrounds, "    [\"{c}\"] = {{ {r:.3}, {g:.3}, {b:.3}, {a:.3} }},");
        }
        SCRIPT.replace("--VERSION--", &self.version).replace("--HAVE--", &have).replace("--COLUMNS--", &columns).replace("--BACKGROUNDS--", &backgrounds).replace("--COMBOS--", &self.combos).replace("--SIDES--", &self.sides).replace("--SHIFTS--", &self.shifts)
    }
}

// how many rows the art's top end takes, its gap and its round end: down to the first row as wide
// as the middle of the body
fn end_rows(tex: &Texture) -> f64 {
    let px = &tex.pixmap;
    let at = |x: u32, y: u32| px.pixel(x, y).map(|c| [c.red(), c.green(), c.blue(), c.alpha()]);
    let alike = |a: [u8; 4], b: [u8; 4]| a.iter().zip(b).all(|(p, q)| p.abs_diff(q) <= 12);
    // some skins paint the end over the stage's colour and leave nothing clear: a top row all one
    // solid colour is that backdrop, and counts as clear wherever it is
    let backdrop = at(0, 0).filter(|&c| c[3] == 255 && (0..px.width()).all(|x| at(x, 0).is_some_and(|o| alike(o, c))));
    let solid = |y: u32| (0..px.width()).filter(|&x| at(x, y).is_some_and(|c| c[3] > 8 && !backdrop.is_some_and(|b| alike(c, b)))).count();
    let middle = solid(px.height() / 2);
    if middle == 0 {
        return 0.0;
    }
    // the full width, give or take an edge pixel: a round end takes several rows for its last few
    // percent, and a cap that stops short of them leaves a notch on both sides
    let wide = (0..px.height()).find(|&y| solid(y) + 1 >= middle).unwrap_or(0);
    // and where the body itself starts: a faint layer over the end, or a fade in, as wide as the
    // body but not its colour, is the end too, or the cap shows the layer and the body loses its end
    let mid = px.height() / 2;
    let layer = |a: [u8; 4], b: [u8; 4]| a.iter().zip(b).all(|(p, q)| p.abs_diff(q) <= 48);
    let body = |y: u32| (0..px.width()).filter(|&x| at(x, y).is_some_and(|c| c[3] > 8 && at(x, mid).is_some_and(|m| layer(c, m)))).count();
    let bodied = (0..px.height()).find(|&y| body(y) + 1 >= middle).unwrap_or(0);
    wide.max(bodied) as f64
}

fn first(asset: Option<&Asset>) -> Option<(&Asset, &Texture)> {
    let a = asset?;
    Some((a, a.image.as_deref()?))
}

// the art redrawn `w` by `h` Etterna units, at twice that in pixels
fn redraw(tex: &Texture, src: [f64; 4], w: f64, h: f64) -> Option<Vec<u8>> {
    let (pw, ph) = ((w * 2.0).round().clamp(1.0, 4096.0) as u32, (h * 2.0).round().clamp(1.0, 4096.0) as u32);
    let mut c = Canvas::new(pw, ph);
    c.image_part(tex, src, [0.0, 0.0, pw as f64, ph as f64], Draw { mips: true, ..Draw::default() });
    c.pixmap.encode_png().ok()
}

// Etterna pads a texture to a power of two and hold parts read into the padding, so they're drawn
// at one with clear edges
fn pot(px: f64) -> u32 {
    (px.round().max(1.0) as u32).next_power_of_two().min(4096)
}

fn upside_down(px: &tiny_skia::Pixmap) -> Option<Vec<u8>> {
    let mut out = px.clone();
    let row = px.width() as usize * 4;
    let h = px.height() as usize;
    for y in 0..h {
        out.data_mut()[y * row..(y + 1) * row].copy_from_slice(&px.data()[(h - 1 - y) * row..(h - y) * row]);
    }
    out.encode_png().ok()
}

fn whole(tex: &Texture) -> [f64; 4] {
    [0.0, 0.0, tex.width(), tex.height()]
}

fn write(dir: &Path, lua: &mut Lua, name: String, png: Option<Vec<u8>>) -> Result<(), String> {
    let Some(png) = png else { return Ok(()) };
    std::fs::write(dir.join(format!("{name} {} (doubleres).png", lua.version)), png).map_err(|e| e.to_string())?;
    lua.have.push(name);
    Ok(())
}

fn column(dir: &Path, p: &Profile, keys: usize, col: usize, hit: f64, units: f64, lua: &mut Lua) -> Result<(), String> {
    let id = format!("{keys}K{}", col + 1);
    let a = p.columns.get(col).cloned().unwrap_or_default();
    let width = p.column_widths.get(col).copied().unwrap_or(p.column_width).max(8.0);
    let w = width * units;
    // a note's height follows its art at WidthForNoteHeightScale, whatever the column's width
    let note_h = |tex: &Texture| tex.height() * (p.note_height_scale.max(1.0) / tex.width()) * units;

    if let Some((_, tex)) = first(a.tap.as_ref()) {
        write(dir, lua, format!("{id} Tap Note"), redraw(tex, whole(tex), w, note_h(tex)))?;
    }
    if let Some((_, tex)) = first(a.head.as_ref().or(a.tap.as_ref())) {
        write(dir, lua, format!("{id} Hold Head"), redraw(tex, whole(tex), w, note_h(tex)))?;
    }
    // Etterna stretches the body over the hold, which would squash a lazer body's art, so the body
    // is a slice from its middle, and its top end (often a gap and a round end) becomes the cap.
    // osu! starts the body's art half a note past the tail, so the cap reaches that far past it and
    // the body stops short by the rest. The tail art goes over the cap, upside down as downscroll
    // draws it
    let half = first(a.head.as_ref().or(a.tap.as_ref())).map_or(w / 2.0, |(_, t)| note_h(t) / 2.0);
    let body = first(a.body.as_ref());
    let tail = first(a.tail.as_ref()).filter(|(_, t)| t.width() > 1.0 && t.height() > 1.0);
    let mut short = 0.0;
    if let Some((asset, tex)) = body {
        let slice = tex.width().min(tex.height());
        let (pw, ph) = (pot(w * 2.0), 128);
        let mut c = Canvas::new(pw, ph);
        c.image_part(tex, [0.0, (tex.height() - slice) / 2.0, tex.width(), slice], [(pw as f64 - w * 2.0) / 2.0, 0.0, w * 2.0, ph as f64], Draw { mips: true, ..Draw::default() });
        write(dir, lua, format!("{id} Hold Body"), c.pixmap.encode_png().ok())?;
        write(dir, lua, format!("{id} Hold Body Up"), upside_down(&c.pixmap))?;
        // the 480ths one texel row spans: lazer stretches its art's full height over a fixed span
        let full = tex.height().max(asset.source_height.unwrap_or(0.0));
        let per_row = if p.lazer_bodies { LAZER_BODY_SPAN / full } else { UNIT / asset.scale } * units;
        let end = end_rows(tex);
        let above = (half / per_row).min(end);
        // whole units: Etterna's metric for it is whole, and the see-through body and cap would
        // overlap by the rest, a brighter line across the hold
        short = ((end - above) * per_row).round();
    }
    if body.is_some() || tail.is_some() {
        let tail_h = tail.map_or(0.0, |(_, t)| note_h(t));
        let reach = half.max(tail_h);
        // the art at the bottom of the texture, which meets the body; the rows above it stay clear.
        // Etterna draws a cap one unit further along than where the body starts, so the art ends a
        // unit (two rows) short of the bottom or the see-through two overlap in a brighter line
        let (pw, ph) = (pot(w * 2.0), pot((reach + short) * 2.0 + 2.0));
        let (x0, y0) = ((pw as f64 - w * 2.0) / 2.0, ph as f64 - (reach + short) * 2.0 - 2.0);
        let mut c = Canvas::new(pw, ph);
        if let Some((asset, tex)) = body {
            let full = tex.height().max(asset.source_height.unwrap_or(0.0));
            let per_row = if p.lazer_bodies { LAZER_BODY_SPAN / full } else { UNIT / asset.scale } * units;
            let top = y0 + (reach - half) * 2.0;
            let rows = ((half + short) / per_row).min(tex.height());
            c.image_part(tex, [0.0, 0.0, tex.width(), rows], [x0, top, w * 2.0, rows * per_row * 2.0], Draw::default());
        }
        if let Some((_, tex)) = tail {
            let (y, h) = (y0 + (reach - tail_h) * 2.0, tail_h * 2.0);
            c.image(tex, x0, y, w * 2.0, h, Draw { mips: true, ..Draw::flipped(y * 2.0 + h) });
        }
        write(dir, lua, format!("{id} Hold Cap"), c.pixmap.encode_png().ok())?;
        // upscroll draws the hold the other way up, the end past the tail at the bottom
        write(dir, lua, format!("{id} Hold Cap Up"), upside_down(&c.pixmap))?;
    }
    if keys == 4 && col == 0 {
        lua.body_short = short;
        lua.body_under_head = half;
    }
    // the keys hang from the bottom of the screen, at their own height
    let stage_h = |asset: &Asset, tex: &Texture| asset.native_height(tex) * UNIT * units;
    if let Some((asset, tex)) = first(a.key.as_ref()) {
        write(dir, lua, format!("{id} Key Up"), redraw(tex, whole(tex), w, stage_h(asset, tex)))?;
    }
    if let Some((asset, tex)) = first(a.key_down.as_ref().or(a.key.as_ref())) {
        write(dir, lua, format!("{id} Key Down"), redraw(tex, whole(tex), w, stage_h(asset, tex)))?;
    }
    let stage = &p.stage;
    if let Some((asset, tex)) = first(stage.light.as_ref()) {
        let art = match stage.light_colors.get(col).copied().flatten() {
            Some(c) => super::canvas::tinted(tex, c),
            None => Texture::new(tex.pixmap.clone()),
        };
        write(dir, lua, format!("{id} Stage Light"), redraw(&art, whole(&art), w, stage_h(asset, tex)))?;
    }
    // the hint is one image across the stage, cut into the columns' shares of it
    if let Some((asset, tex)) = first(stage.hint.as_ref()) {
        let share = tex.width() / keys as f64;
        let h = stage_h(asset, tex) * HINT_SCALE;
        write(dir, lua, format!("{id} Stage Hint"), redraw(tex, [share * col as f64, 0.0, share, tex.height()], w, h))?;
    }
    for (asset, scale, name) in [(stage.lighting.as_ref(), p.lighting_scales.get(col), "Glow Tap"), (stage.lighting_hold.as_ref(), p.hold_lighting_scales.get(col), "Glow Hold")] {
        let Some(asset) = asset.map(defaults::lighting_frame) else { continue };
        let Some(tex) = asset.image.as_deref() else { continue };
        let s = UNIT * units * scale.copied().unwrap_or(1.0);
        write(dir, lua, format!("{id} {name}"), redraw(tex, whole(tex), asset.native_width(tex) * s, asset.native_height(tex) * s))?;
    }

    let light = 480.0 - p.light_position.unwrap_or(413.0);
    lua.columns.push((id.clone(), [hit * units, (hit - light) * units, w]));
    let [r, g, b, alpha] = p.backgrounds.get(col).copied().flatten().unwrap_or([0, 0, 0, 255]);
    lua.backgrounds.push((id, [r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0, alpha as f64 / 255.0]));
    Ok(())
}

// StageLeft and StageRight as osu! draws them, the screen's height at their own width against the
// stage's edges, and StageBottom at its own size on the screen's bottom, under the stage's middle
fn sides(dir: &Path, p: &Profile, keys: usize, hit: f64, units: f64, lua: &mut Lua) -> Result<(), String> {
    let id = format!("{keys}K{keys}");
    let width = |col: usize| p.column_widths.get(col).copied().unwrap_or(p.column_width).max(8.0) * units;
    let right = width(keys - 1) / 2.0;
    let left = -middles(p, keys)[keys - 1] * units - width(0) / 2.0;
    let mut out = String::new();
    let stage = &p.stage;
    for (asset, name) in [(stage.left.as_ref(), "Stage Left"), (stage.right.as_ref(), "Stage Right"), (stage.bottom.as_ref(), "Stage Bottom")] {
        let Some((asset, tex)) = first(asset) else { continue };
        let (w, h, x) = match name {
            "Stage Bottom" => {
                let (w, h) = (asset.native_width(tex) * units, asset.native_height(tex) * units);
                (w, h, (left + right - w) / 2.0)
            }
            _ => {
                let w = asset.native_width(tex) * UNIT * units;
                (w, 480.0 * units, if name == "Stage Left" { left - w } else { right })
            }
        };
        if w < 0.5 || h < 0.5 {
            continue;
        }
        write(dir, lua, format!("{id} {name}"), redraw(tex, whole(tex), w, h))?;
        let _ = write!(out, "{{ piece = \"{name}\", x = {x:.3}, y = {:.3} }}, ", hit * units);
    }
    if !out.is_empty() {
        let _ = writeln!(lua.sides, "    [\"{id}\"] = {{ {out}}},");
    }
    Ok(())
}

// the combo in the skin's digits: "Hashi Combo 0 <version>.png" and on, written once, and where and how big
// they're drawn for this keycount, in the last column's units. `notefield_y` is downscroll's
fn combo(dir: &Path, p: &Profile, settings: &load::Settings, keys: usize, zoom: f64, notefield_y: f64, lua: &mut Lua) -> Result<bool, String> {
    let Some(font) = p.combo.as_ref().filter(|_| !p.combo_hidden) else { return Ok(false) };
    let digits: Option<Vec<(&Asset, &Texture)>> = (0..10).map(|d| first(font.digits.get(d)?.as_ref())).collect();
    let Some(digits) = digits else { return Ok(false) };
    for (d, (_, tex)) in digits.iter().enumerate() {
        let file = dir.join(format!("Hashi Combo {d} {}.png", lua.version));
        if !file.exists() {
            std::fs::write(&file, tex.pixmap.encode_png().map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        }
    }
    let unit = UNIT * p.combo_scale / zoom;
    let sizes: Vec<(f64, f64)> = digits.iter().map(|(a, t)| (a.native_width(t) * unit, a.native_height(t) * unit)).collect();
    let cell = sizes.iter().map(|s| s.0).fold(0.0, f64::max);
    let tallest = sizes.iter().map(|s| s.1).fold(0.0, f64::max);
    // the receptors sit 164 + notefield_y below the player's middle, the combo's middle is where the
    // skin puts it
    let y = 480.0 - s_position(p.combo_position, settings.combo_position) * UNIT - 240.0;
    let from_receptor = (y - 164.0 - notefield_y) / zoom;
    // upscroll mirrors where it is, not the digits
    let (y, y_up) = (from_receptor + p.combo_origin * tallest, -from_receptor + p.combo_origin * tallest);
    let x = -middles(p, keys)[keys - 1] / 2.0 / zoom;
    let mut sz = String::new();
    for (w, h) in &sizes {
        let _ = write!(sz, "{{ {w:.3}, {h:.3} }}, ");
    }
    let _ = writeln!(lua.combos, "    [\"{keys}\"] = {{ x = {x:.3}, y = {y:.3}, y_up = {y_up:.3}, cell = {cell:.3}, overlap = {:.3}, sizes = {{ {sz}}} }},", font.overlap * unit);
    Ok(true)
}

// the 4K judgements as Etterna's six-frame sheet, W1 to Miss: osu!'s 300g, 300, 200, 100, 50, miss
fn sheet(p: &Profile) -> Option<Vec<u8>> {
    let arts: Vec<Option<(&Asset, &Texture)>> = (1..=6).map(|j| first(p.judgements.get(j).and_then(Option::as_ref))).collect();
    let size = |(a, t): (&Asset, &Texture)| (a.native_width(t), a.native_height(t));
    let (w, h) = arts.iter().flatten().map(|x| size(*x)).fold((0.0f64, 0.0f64), |(w, h), (a, b)| (w.max(a), h.max(b)));
    if w < 1.0 || h < 1.0 {
        return None;
    }
    let (fw, fh) = ((w * 2.0).round() as u32, (h * 2.0).round() as u32);
    let mut c = Canvas::new(fw, fh * 6);
    for (i, art) in arts.iter().enumerate() {
        let Some((a, t)) = art else { continue };
        let (aw, ah) = size((a, t));
        let (x, y) = ((w - aw), (h - ah) + 2.0 * h * i as f64);
        c.image(t, x, y, aw * 2.0, ah * 2.0, Draw { mips: true, blend: BlendMode::SourceOver, ..Draw::default() });
    }
    c.pixmap.encode_png().ok()
}

// bodies tile rather than stretch: a stretched body is drawn from the hold's very start however far
// off screen, and Etterna leaves a segment out every 170 of them, a gap across long holds
// the art's version, which a running Etterna's watcher compares with the one it loaded
pub(crate) const ART: &str = "Hashi art.txt";

// put on Etterna's overlay by the noteskin, which stays up between songs: about once a second it runs
// the noteskin's check, which picks up new art and settings at song select
const WATCHER: &str = r#"-- made by Hashi: keeps the noteskin Hashi made up to date while Etterna runs
local wait = 0
return Def.ActorFrame {
    InitCommand = function(self)
        self:SetUpdateFunction(function(_, delta)
            HashiWatcherBeat = GetTimeSinceStart()
            wait = wait - delta
            if wait > 0 or not HashiWatch then return end
            wait = 1
            local ok, err = pcall(HashiWatch)
            if not ok then Trace("Hashi watcher: " .. tostring(err)) end
        end)
    end,
}
"#;

const METRICS: &str = "[Global]
FallbackNoteSkin=common

[NoteDisplay]
UseStretchHolds=0
StartDrawingHoldBodyOffsetFromHead=--START--
StopDrawingHoldBodyOffsetFromTail=--STOP--
HoldLetGoGrayPercent=0.5
FlipHeadAndTailWhenReverse=1
FlipHoldBodyWhenReverse=0
DrawHoldHeadForTapsOnSameRow=1
TapHoldRollOnRowMeansHold=1
";

const SCRIPT: &str = r#"-- made by Hashi from an osu! skin. Each column's art is picked by keycount, laid out for
-- downscroll with the receptor at the skin's hit position, and mirrored when Etterna plays
-- without Reverse
local common = ... or {}
local ret = {}
for k, v in pairs(common) do ret[k] = v end

local version = "--VERSION--"

local have = {
--HAVE--}

local sides = {
--SIDES--}

local columns = {
--COLUMNS--}

local backgrounds = {
--BACKGROUNDS--}

local combos = {
--COMBOS--}

local shifts = {
--SHIFTS--}

local function column_id()
    local style = GAMESTATE:GetCurrentStyle()
    if not style then return nil end
    local keys = style:ColumnsPerPlayer()
    local button = Var "Button"
    local controller = tostring(Var "Controller")
    local second = controller == "GameController_2" or controller == "1"
    local doubles = keys == 8 or keys == 10
    local found = nil
    for i = 1, keys do
        local info = style:GetColumnInfo(PLAYER_1, i)
        if info and info.Name == button then
            if not doubles or (i > keys / 2) == second then
                found = i
                break
            end
            found = found or i
        end
    end
    return found and (keys .. "K" .. found) or nil
end

-- upscroll: Etterna without Reverse, as the notefield loading this has it
local function upscroll()
    local ok, reverse = pcall(function() return GAMESTATE:GetPlayerState():GetCurrentPlayerOptions():UsingReverse() end)
    return ok and reverse == false
end

-- `y` below the receptor in downscroll; in upscroll above it, the art upside down
local function place(self, y, up)
    if up then self:y(-y):zoomy(-1) else self:y(y) end
end

local function path(id, piece)
    local name = id .. " " .. piece
    return have[name] and NOTESKIN:GetPath(id, piece) or nil
end

local function sprite(file, init)
    return Def.Sprite { Texture = file, InitCommand = init }
end

-- a real (empty) texture: Etterna draws hold caps from the texture and crashes on a sprite without one
local function blank()
    return Def.Sprite { Texture = NOTESKIN:GetPath("Hashi", "Blank") }
end

-- the combo in the skin's digits, centred over the stage as osu! draws it; hidden at 0. It's drawn
-- with the last column's explosions, the layer over every column's background and the notes
local function combo(id, up)
    local keys, col = id:match("^(%d+)K(%d+)$")
    local c = keys == col and combos[keys]
    if not c then return nil end
    local slots = 6
    local f = Def.ActorFrame {
        InitCommand = function(self) self:xy(c.x, up and c.y_up or c.y):visible(false) end,
        ComboChangedMessageCommand = function(self, params)
            local stats = params.PlayerStageStats
            local n = stats and stats:GetCurrentCombo() or 0
            local text = tostring(n)
            if n <= 0 or #text > slots then
                self:visible(false)
                return
            end
            self:visible(true)
            local total = c.cell * #text - c.overlap * (#text - 1)
            for i = 1, slots do
                local slot = self:GetChild("slot" .. i)
                local d = i <= #text and tonumber(text:sub(i, i)) or nil
                for k = 0, 9 do
                    slot:GetChild("d" .. k):visible(k == d)
                end
                slot:x(-total / 2 + (i - 1) * (c.cell - c.overlap) + c.cell / 2)
            end
        end,
    }
    for i = 1, slots do
        local slot = Def.ActorFrame { Name = "slot" .. i }
        for k = 0, 9 do
            local size = c.sizes[k + 1]
            slot[#slot + 1] = Def.Sprite {
                Name = "d" .. k,
                Texture = NOTESKIN:GetPath("Hashi", "Combo " .. k),
                InitCommand = function(self) self:zoomto(size[1], size[2]):visible(false) end,
            }
        end
        f[#f + 1] = slot
    end
    return f
end

-- Etterna spaces columns evenly, the theme spreading them by its spacing; columns the skin spaces
-- its own way are put back where it has them, after the theme places them as a song starts
-- GetDescendant came in 0.74
local function notefield(top)
    if top.GetDescendant then return top:GetDescendant("PlayerP1", "NoteField") end
    local player = top:GetChild("PlayerP1")
    return player and player:GetChild("NoteField")
end

local function spread(keys)
    local off = shifts[keys]
    local top = SCREENMAN:GetTopScreen()
    local nf = off and top and notefield(top)
    if not nf then return end
    local cols = nf:get_column_actors()
    local inc = MovableValues and MovableValues.NoteFieldSpacing or 0
    local half = math.floor(#cols / 2)
    for i, col in ipairs(cols) do
        col:x((i - half - 1) * inc + (off[i] or 0))
    end
end

local function receptor(id, up)
    local c = columns[id]
    local bg = backgrounds[id] or { 0, 0, 0, 1 }
    local t = Def.ActorFrame {}
    local keys = tonumber(id:match("^(%d+)K1$"))
    if keys and shifts[keys] then
        -- the theme sets them as gameplay begins and again for a playlist's next song
        local wait = 0
        t.InitCommand = function(self)
            self:SetUpdateFunction(function(_, delta)
                wait = wait - delta
                if wait > 0 then return end
                wait = 0.25
                pcall(spread, keys)
            end)
        end
    end
    t[#t + 1] = Def.Quad {
        InitCommand = function(self)
            -- the whole column, above and below the line, so it reads the same both ways up
            self:zoomto(c.width, 4000):diffuse({ bg[1], bg[2], bg[3], bg[4] })
        end,
    }
    local light = path(id, "Stage Light")
    if light then
        t[#t + 1] = sprite(light, function(self)
            place(self:valign(1):diffusealpha(0), c.light, up)
        end) .. {
            PressCommand = function(self) self:finishtweening():diffusealpha(1) end,
            LiftCommand = function(self) self:finishtweening():linear(0.12):diffusealpha(0) end,
        }
    end
    local hint = path(id, "Stage Hint")
    if hint then
        t[#t + 1] = sprite(hint, function(self) place(self, 0, up) end)
    end
    local key_up, key_down = path(id, "Key Up"), path(id, "Key Down")
    if key_up then
        t[#t + 1] = sprite(key_up, function(self) place(self:valign(1), c.gap, up) end) .. {
            PressCommand = function(self) self:visible(key_down == nil) end,
            LiftCommand = function(self) self:visible(true) end,
        }
    end
    if key_down then
        t[#t + 1] = sprite(key_down, function(self) place(self:valign(1):visible(false), c.gap, up) end) .. {
            PressCommand = function(self) self:visible(true) end,
            LiftCommand = function(self) self:visible(false) end,
        }
    end
    return t
end

local function explosion(id, up)
    local t = Def.ActorFrame {}
    local tap, hold = path(id, "Glow Tap"), path(id, "Glow Hold")
    if tap then
        local glow = function(self)
            self:finishtweening():diffusealpha(1):linear(0.17):diffusealpha(0)
        end
        t[#t + 1] = sprite(tap, function(self) place(self:blend("BlendMode_Add"):diffusealpha(0), 0, up) end) .. {
            W1Command = glow, W2Command = glow, W3Command = glow, W4Command = glow, W5Command = glow,
            HeldCommand = glow,
        }
    end
    if hold then
        t[#t + 1] = sprite(hold, function(self) place(self:blend("BlendMode_Add"):visible(false), 0, up) end) .. {
            HoldingOnCommand = function(self) self:visible(true) end,
            HoldingOffCommand = function(self) self:visible(false) end,
            RollOnCommand = function(self) self:visible(true) end,
            RollOffCommand = function(self) self:visible(false) end,
        }
    end
    for _, s in ipairs(sides[id] or {}) do
        t[#t + 1] = sprite(path(id, s.piece), function(self) place(self:halign(0):valign(1):x(s.x), s.y, up) end)
    end
    local digits = combo(id, up)
    if digits then
        t[#t + 1] = digits
    end
    return t
end

-- Etterna's element names, lowercased: it asks for "Hold Bottomcap Active" and the like
local pieces = {
    ["tap note"] = "Tap Note",
    ["hold head active"] = "Hold Head", ["hold head inactive"] = "Hold Head",
    ["roll head active"] = "Hold Head", ["roll head inactive"] = "Hold Head",
    ["hold body active"] = "Hold Body", ["hold body inactive"] = "Hold Body",
    ["roll body active"] = "Hold Body", ["roll body inactive"] = "Hold Body",
    -- downscroll draws the hold unflipped, so its top cap is the end past the tail
    ["hold topcap active"] = "Hold Cap", ["hold topcap inactive"] = "Hold Cap",
    ["roll topcap active"] = "Hold Cap", ["roll topcap inactive"] = "Hold Cap",
}

local blanks = {
    ["hold bottomcap active"] = true, ["hold bottomcap inactive"] = true,
    ["roll bottomcap active"] = true, ["roll bottomcap inactive"] = true,
    ["hold tail active"] = true, ["hold tail inactive"] = true,
    ["roll tail active"] = true, ["roll tail inactive"] = true,
}

-- without Reverse the hold isn't flipped: the end past the tail is its bottom cap, and the art is
-- upside down
local pieces_up, blanks_up = {}, {}
for k, v in pairs(pieces) do
    if k:find("topcap") then blanks_up[k] = true
    elseif v == "Hold Body" then pieces_up[k] = "Hold Body Up"
    else pieces_up[k] = v end
end
for k in pairs(blanks) do
    if k:find("bottomcap") then pieces_up[k] = "Hold Cap Up" else blanks_up[k] = true end
end

-- the settings Hashi left while Etterna was open, applied once as a notefield loads: speed,
-- downscroll and size for every level of the player's options, the theme's places and sizes, the
-- judgements. The theme saves them itself, and the version applied goes back in a file for Hashi
local levels = { "ModsLevel_Preferred", "ModsLevel_Stage", "ModsLevel_Song", "ModsLevel_Current" }

local function apply_pending(dir)
    local text = lua.ReadFile(dir .. "Hashi settings.lua")
    local chunk = text and loadstring(text)
    local s = chunk and chunk()
    if type(s) ~= "table" or not s.version then return end
    -- Etterna only lets Lua write under Save
    local applied = lua.ReadFile("/Save/Hashi applied.txt")
    if applied and applied:match("^%s*(.-)%s*$") == s.version then return end

    local ps = GAMESTATE:GetPlayerState()
    local keymode = getCurrentKeyMode and getCurrentKeyMode()
    local up = keymode and s.modes[keymode] and s.modes[keymode].up
    for _, level in ipairs(levels) do
        local po = ps:GetPlayerOptions(level)
        po:CMod(s.cmod)
        if s.noteskin then po:NoteSkin(s.noteskin) end
        po:Reverse(up and 0 or 1)
        po:Mini(2 - s.receptor_size / 50)
    end
    -- the places, sizes and judgements are worked out for Rebirth's tables: another theme's, even
    -- one with the same names, is left as it is, as it is with Etterna closed
    local rebirth = THEME:GetCurThemeName() == "Rebirth"
    if rebirth and playerConfig then
        local data = playerConfig:get_data()
        data.ReceptorSize = s.receptor_size
        for mode, v in pairs(s.modes) do
            local xy, size = data.GameplayXYCoordinates[mode], data.GameplaySizes[mode]
            for k, n in pairs(v.xy) do if xy then xy[k] = n end end
            for k, n in pairs(v.size) do if size then size[k] = n end end
        end
        playerConfig:set_dirty()
        playerConfig:save()
        -- the theme read these as the screen loaded, and places the notefield from them as it begins
        local mode = getCurrentKeyMode and getCurrentKeyMode()
        if MovableValues and mode and s.modes[mode] then
            for k, n in pairs(s.modes[mode].xy) do MovableValues[k] = n end
            for k, n in pairs(s.modes[mode].size) do MovableValues[k] = n end
        end
    end
    if rebirth and assetsConfig and s.judgment then
        local guid = PROFILEMAN:GetProfile(PLAYER_1):GetGUID()
        assetsConfig:get_data().judgment[guid] = s.judgment
        assetsConfig:set_dirty()
        assetsConfig:save()
    end
    -- Hashi rewrote Keymaps.ini; Etterna keeps its keys in memory and writes them back as it closes
    if s.keys and INPUTMAPPER then INPUTMAPPER:ReadMappingsFromDisk() end

    local f = RageFileUtil.CreateRageFile()
    if f:Open("/Save/Hashi applied.txt", 2) then
        f:Write(s.version)
        f:Close()
    end
    f:destroy()
end

-- what the watcher runs between songs: Etterna's noteskin reload, as F2 does it, once Hashi has
-- written new art, and any settings Hashi left
-- songs Hashi made since Etterna started, loaded as Ctrl+Q at song select does. Save keeps which
-- were, so a restart doesn't load them again
local function new_songs(dir)
    local want = lua.ReadFile(dir .. "Hashi songs.txt")
    want = want and want:match("^%s*(.-)%s*$")
    if not want or want == "" or want == HashiSongsSeen then return end
    HashiSongsSeen = want
    local done = lua.ReadFile("/Save/Hashi songs.txt")
    if done and done:match("^%s*(.-)%s*$") == want then return end
    SONGMAN:DifferentialReload()
    local f = RageFileUtil.CreateRageFile()
    if f:Open("/Save/Hashi songs.txt", 2) then
        f:Write(want)
        f:Close()
    end
    f:destroy()
end

HashiWatch = function()
    local top = SCREENMAN:GetTopScreen()
    if not top or top:GetName():find("Gameplay") then return end
    local dir = HashiFolder
    if not dir then return end
    new_songs(dir)
    local art = lua.ReadFile(dir .. "Hashi art.txt")
    art = art and art:match("^%s*(.-)%s*$")
    -- once per new version, should the reload not take
    if art and art ~= version and art ~= HashiReloadedFor then
        HashiReloadedFor = art
        FILEMAN:FlushDirCache("/NoteSkins/")
        GAMESTATE:RefreshNoteSkinData()
    end
    apply_pending(dir)
end

-- the watcher goes on the overlay the first time a notefield loads, and again if a theme reload
-- took it away
local function watch(dir)
    HashiFolder = dir
    if HashiWatcherBeat and GetTimeSinceStart() - HashiWatcherBeat < 3 then return end
    -- only 0.75 lets Lua reach the overlay; before it, notefields still pick changes up as they load
    local overlays = SCREENMAN.GetOverlayScreens and SCREENMAN:GetOverlayScreens()
    local overlay = overlays and overlays[1]
    if overlay then
        overlay:AddChildFromPath(dir .. "Hashi watcher.lua")
        HashiWatcherBeat = GetTimeSinceStart()
    end
end

-- the art on disk against the art this script came with: Hashi can swap a skin in after Etterna
-- started and before the watcher is up, and then the first notefield reloads the noteskin itself
local checked_at = -10
local function stale()
    local now = GetTimeSinceStart()
    if now - checked_at < 2 then return nil end
    checked_at = now
    local blank = NOTESKIN:GetPath("Hashi", "Blank")
    local dir = blank and blank:match("^(.*/)")
    local art = dir and lua.ReadFile(dir .. "Hashi art.txt")
    art = art and art:match("^%s*(.-)%s*$")
    if art and art ~= version and art ~= HashiReloadedFor then return art end
end

-- the modifiers as the results screen lists them, for Hashi to send as a play starts: the
-- notefield loads its noteskin as gameplay begins
local options_at = -10
local function options()
    local now = GetTimeSinceStart()
    if now - options_at < 2 then return end
    options_at = now
    local text = GAMESTATE:GetPlayerState():GetPlayerOptionsString("ModsLevel_Current")
    local song = GAMESTATE:GetSongOptionsString()
    if song and song ~= "" then text = (text ~= "" and text .. ", " or "") .. song end
    local f = RageFileUtil.CreateRageFile()
    if f:Open("/Save/Hashi options.txt", 2) then
        f:Write(text)
        f:Close()
    end
    f:destroy()
end

ret.Load = function()
    pcall(options)
    local ok, art = pcall(stale)
    if ok and art then
        HashiReloadedFor = art
        FILEMAN:FlushDirCache("/NoteSkins/")
        GAMESTATE:RefreshNoteSkinData()
        return NOTESKIN:LoadActor(Var "Button", Var "Element")
    end
    local element = string.lower(Var "Element")
    local id = column_id()
    if id and element == "receptor" and id:match("K1$") then
        local ok, err = pcall(function()
            local dir = NOTESKIN:GetPath("Hashi", "Blank"):match("^(.*/)")
            if not dir then return end
            apply_pending(dir)
            watch(dir)
        end)
        if not ok then Trace("Hashi: " .. tostring(err)) end
    end
    if id and columns[id] then
        local up = upscroll()
        if element == "receptor" then return receptor(id, up) end
        if element == "explosion" then return explosion(id, up) end
        local piece = (up and pieces_up or pieces)[element]
        if piece then
            local file = path(id, piece)
            if file then
                if Var "SpriteOnly" then
                    return Def.Sprite { Texture = file }
                end
                -- a note sits on the line with its bottom edge, as in osu!, and flips with the stage
                return sprite(file, function(self) place(self:valign(1), 0, up) end)
            end
            if piece:find("Hold Cap") then return blank() end
        end
        if (up and blanks_up or blanks)[element] then return blank() end
    end
    return common.Load()
end
ret.CommonLoad = ret.Load

return ret
"#;

#[cfg(test)]
mod tests {
    // converts the skin in HASHI_SKIN into the Etterna in HASHI_ETTERNA, to look at in game
    #[test]
    #[ignore]
    fn convert_a_local_skin() {
        let skin = std::env::var("HASHI_SKIN").unwrap();
        let etterna = std::env::var("HASHI_ETTERNA").unwrap();
        let name = std::env::var("HASHI_SKIN_NAME").unwrap_or_else(|_| "osu! skin".into());
        let out = super::convert(std::path::Path::new(&skin), std::path::Path::new(&etterna), &name, &Default::default(), None).unwrap();
        println!("{} {:?}", out.dir.display(), out.judgements);
    }

    // edits made for Etterna go into its noteskin, and the osu! skin's folder stays as it was
    #[test]
    fn edits_go_into_the_noteskin_only() {
        let root = std::env::temp_dir().join(format!("hashi-ett-edits-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (skin, etterna) = (root.join("skin"), root.join("etterna"));
        std::fs::create_dir_all(&skin).unwrap();
        std::fs::create_dir_all(&etterna).unwrap();
        std::fs::write(skin.join("skin.ini"), "[General]\nName: t\n\n[Mania]\nKeys: 4\nHitPosition: 400\n").unwrap();
        let listing = || {
            let mut l: Vec<_> = std::fs::read_dir(&skin).unwrap().flatten().map(|e| (e.file_name(), std::fs::read(e.path()).unwrap())).collect();
            l.sort();
            l
        };
        let before = listing();
        let y = |edits: &std::collections::BTreeMap<usize, String>| super::convert(&skin, &etterna, "t", edits, None).unwrap().layouts.iter().find(|l| l.keys == 4).unwrap().notefield_y;
        let plain = y(&Default::default());
        let moved = y(&[(4, r#"{"hitPosition":300}"#.to_string())].into());
        assert!((plain - moved).abs() > 1.0, "{plain} {moved}");
        assert!(listing() == before);
        let _ = std::fs::remove_dir_all(&root);
    }

    // a round end painted over black, with nothing see-through, is found as one cut out of clear art is
    #[test]
    fn an_end_painted_over_a_backdrop_is_found() {
        let art = |clear: bool| {
            let mut px = tiny_skia::Pixmap::new(20, 200).unwrap();
            let backdrop = if clear { tiny_skia::Color::TRANSPARENT } else { tiny_skia::Color::BLACK };
            px.fill(backdrop);
            let body = tiny_skia::PremultipliedColorU8::from_rgba(0x37, 0x39, 0x44, 255).unwrap();
            let width = px.width() as usize;
            // a gap of 30 rows, then an end that widens over 10 to a body two pixels in from each side
            for y in 30..200usize {
                let inset = 2 + 10usize.saturating_sub(y - 30).min(8);
                for x in inset..width - inset {
                    px.pixels_mut()[y * width + x] = body;
                }
            }
            super::Texture::new(px)
        };
        assert_eq!(super::end_rows(&art(true)), 40.0);
        assert_eq!(super::end_rows(&art(false)), 40.0);
    }

    // a faint layer as wide as the body over its round end, as Hashi's own long note art has: the
    // end goes down to where the body's colour is full width, layer and round end both
    #[test]
    fn a_layer_over_the_end_stays_with_it() {
        let mut px = tiny_skia::Pixmap::new(20, 400).unwrap();
        let width = px.width() as usize;
        let layer = tiny_skia::PremultipliedColorU8::from_rgba(51, 51, 51, 51).unwrap();
        let body = tiny_skia::PremultipliedColorU8::from_rgba(91, 127, 153, 180).unwrap();
        for y in 0..400usize {
            for x in 2..width - 2 {
                // the layer from the top, the body's end widening over rows 40 to 50 under it
                let inset = if y < 40 { width } else { 2 + 10usize.saturating_sub(y - 40).min(8) };
                px.pixels_mut()[y * width + x] = if x >= inset && x < width - inset { body } else { layer };
            }
        }
        assert_eq!(super::end_rows(&super::Texture::new(px)), 50.0);
    }

    // an edit made for osu! is in what Etterna gets, as it's in what the game draws
    #[test]
    fn the_skin_is_taken_as_the_game_draws_it() {
        let root = std::env::temp_dir().join(format!("hashi-ett-drawn-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (skin, etterna) = (root.join("skin"), root.join("etterna"));
        std::fs::create_dir_all(&skin).unwrap();
        std::fs::create_dir_all(&etterna).unwrap();
        let ini = |hit: u32| format!("[General]\nName: t\n\n[Mania]\nKeys: 4\nHitPosition: {hit}\n");
        let y = || super::convert(&skin, &etterna, "t", &Default::default(), None).unwrap().layouts.iter().find(|l| l.keys == 4).unwrap().notefield_y;
        std::fs::write(skin.join("skin.ini"), ini(400)).unwrap();
        let before = y();
        std::fs::write(skin.join("skin.ini"), ini(300)).unwrap();
        let edited = y();
        assert!((before - edited).abs() > 1.0, "{before} {edited}");
        std::fs::write(skin.join("skin.ini.hashi-backup"), ini(400)).unwrap();
        assert_eq!(y(), edited);
        let _ = std::fs::remove_dir_all(&root);
    }

    // the stage's sides go beside the stage from the last column, in osu!'s default art for a skin with none
    #[test]
    fn the_stage_keeps_its_sides() {
        let root = std::env::temp_dir().join(format!("hashi-ett-sides-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (skin, etterna) = (root.join("skin"), root.join("etterna"));
        std::fs::create_dir_all(&skin).unwrap();
        std::fs::create_dir_all(&etterna).unwrap();
        std::fs::write(skin.join("skin.ini"), "[General]\nName: t\n\n[Mania]\nKeys: 4\n").unwrap();
        let made = super::convert(&skin, &etterna, "t", &Default::default(), None).unwrap();
        let lua = std::fs::read_to_string(made.dir.join("NoteSkin.lua")).unwrap();
        let line = lua.lines().find(|l| l.starts_with("    [\"4K4\"] = { { piece = \"Stage Left\"")).unwrap_or_else(|| panic!("{lua}"));
        assert!(line.contains("\"Stage Right\""), "{line}");
        let files: Vec<String> = std::fs::read_dir(&made.dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert!(files.iter().any(|f| f.starts_with("4K4 Stage Left ")) && files.iter().any(|f| f.starts_with("4K4 Stage Right ")), "{files:?}");
        if std::process::Command::new("luac").arg("-v").output().is_ok() {
            let check = std::process::Command::new("luac").args(["-p", "-"]).stdin(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
            use std::io::Write as _;
            check.stdin.as_ref().unwrap().write_all(lua.as_bytes()).unwrap();
            let out = check.wait_with_output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        }
        let _ = std::fs::remove_dir_all(&root);
    }
}
