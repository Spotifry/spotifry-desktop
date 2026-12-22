//! Winamp 2 skins (`.wsz`): reading the zip, and what to draw where for the player's state.
//! The sheet layout is Winamp's own, so every number here is fixed by the format.

use image::RgbaImage;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{Cursor, Read};
use std::sync::Arc;

pub const SIZE: (u32, u32) = (275, 116);
pub const PL_H: u32 = 174;
pub const PL_ROWS: usize = 8;
pub const ROW_H: u32 = 13;
/// The main window and the open ones under it, in skin pixels.
pub fn height(eq: bool, pl: bool) -> u32 {
    SIZE.1 + if eq { SIZE.1 } else { 0 } + if pl { PL_H } else { 0 }
}

const MAX_ENTRY: u64 = 8 * 1024 * 1024;
const MAX_ENTRIES: usize = 256;
/// The format's largest sheet is 433 tall; bigger ones only cost time and memory.
const MAX_SIDE: u32 = 512;
/// Letters that fit the 154 px title box.
pub const TITLE_CELLS: usize = 30;
const TITLE_GAP: &str = "  ***  ";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Sheet {
    Main,
    Titlebar,
    Cbuttons,
    Posbar,
    Volume,
    Balance,
    Shufrep,
    Playpaus,
    Monoster,
    Numbers,
    Text,
    Eqmain,
    Pledit,
}

const NAMES: [(&str, Sheet); 14] = [
    ("main.bmp", Sheet::Main),
    ("titlebar.bmp", Sheet::Titlebar),
    ("cbuttons.bmp", Sheet::Cbuttons),
    ("posbar.bmp", Sheet::Posbar),
    ("volume.bmp", Sheet::Volume),
    ("balance.bmp", Sheet::Balance),
    ("shufrep.bmp", Sheet::Shufrep),
    ("playpaus.bmp", Sheet::Playpaus),
    ("monoster.bmp", Sheet::Monoster),
    ("numbers.bmp", Sheet::Numbers),
    ("nums_ex.bmp", Sheet::Numbers),
    ("text.bmp", Sheet::Text),
    ("eqmain.bmp", Sheet::Eqmain),
    ("pledit.bmp", Sheet::Pledit),
];

#[derive(Debug, PartialEq)]
pub struct Skin {
    pub sheets: HashMap<Sheet, Arc<RgbaImage>>,
    /// Tells two skins' textures apart.
    pub stamp: u64,
    pub colors: Colors,
}

/// The playlist's colours, from `pledit.txt`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Colors {
    pub normal: [u8; 3],
    pub current: [u8; 3],
    pub bg: [u8; 3],
    pub selected: [u8; 3],
}

impl Default for Colors {
    fn default() -> Self {
        Self {
            normal: [0, 255, 0],
            current: [255; 3],
            bg: [0; 3],
            selected: [0, 0, 255],
        }
    }
}

fn colors(text: &str) -> Colors {
    let mut out = Colors::default();
    for (key, value) in text.lines().filter_map(|l| l.split_once('=')) {
        let slot = match key.trim().to_ascii_lowercase().as_str() {
            "normal" => &mut out.normal,
            "current" => &mut out.current,
            "normalbg" => &mut out.bg,
            "selectedbg" => &mut out.selected,
            _ => continue,
        };
        let hex = value.trim().trim_start_matches('#').get(..6);
        if let Some(n) = hex.and_then(|h| u32::from_str_radix(h, 16).ok()) {
            let [_, r, g, b] = n.to_be_bytes();
            *slot = [r, g, b];
        }
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SkinError {
    NotASkin,
    TooBig,
    /// It could not be written into the data folder.
    NotKept,
}

pub fn load(bytes: &[u8]) -> Result<Skin, SkinError> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| SkinError::NotASkin)?;
    if zip.len() > MAX_ENTRIES {
        return Err(SkinError::TooBig);
    }
    let mut sheets = HashMap::new();
    let mut playlist_colors = None;
    let mut tried = std::collections::HashSet::new();
    for i in 0..zip.len() {
        let Ok(file) = zip.by_index(i) else { continue };
        let name = file
            .name()
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        let sheet = NAMES.iter().find(|(n, _)| *n == name).map(|&(_, sheet)| sheet);
        if sheet.is_none() && name != "pledit.txt" {
            continue;
        }
        // one try per name, or 256 broken copies of one picture are all unpacked
        if sheet.is_some_and(|s| sheets.contains_key(&s)) || !tried.insert(name) {
            continue;
        }
        // the declared size can lie, so the read is capped too
        if file.size() > MAX_ENTRY {
            return Err(SkinError::TooBig);
        }
        let mut data = Vec::new();
        if file.take(MAX_ENTRY + 1).read_to_end(&mut data).is_err() {
            continue;
        }
        if data.len() as u64 > MAX_ENTRY {
            return Err(SkinError::TooBig);
        }
        let Some(sheet) = sheet else {
            playlist_colors = Some(colors(&String::from_utf8_lossy(&data)));
            continue;
        };
        let mut reader = image::ImageReader::with_format(Cursor::new(&data), image::ImageFormat::Bmp);
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(MAX_SIDE);
        limits.max_image_height = Some(MAX_SIDE);
        reader.limits(limits);
        if let Ok(picture) = reader.decode() {
            sheets.insert(sheet, Arc::new(picture.into_rgba8()));
        }
    }
    if !sheets.contains_key(&Sheet::Main) {
        return Err(SkinError::NotASkin);
    }
    let mut hash = DefaultHasher::new();
    bytes.hash(&mut hash);
    Ok(Skin {
        sheets,
        stamp: hash.finish(),
        colors: playlist_colors.unwrap_or_default(),
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hit {
    Menu,
    Minimize,
    Shade,
    Close,
    Prev,
    Play,
    Pause,
    Stop,
    Next,
    Eject,
    Seek,
    Volume,
    Shuffle,
    Repeat,
    Eq,
    Pl,
    EqClose,
    EqOn,
    EqPresets,
    EqBand(u8),
    PlClose,
    PlScroll,
}

/// `x, y, w, h` of what can be pressed, in the skin pixels of its own window.
pub fn area(hit: Hit) -> [u32; 4] {
    match hit {
        Hit::Menu => [6, 3, 9, 9],
        Hit::Minimize => [244, 3, 9, 9],
        Hit::Shade => [254, 3, 9, 9],
        Hit::Close => [264, 3, 9, 9],
        Hit::Prev => [16, 88, 23, 18],
        Hit::Play => [39, 88, 23, 18],
        Hit::Pause => [62, 88, 23, 18],
        Hit::Stop => [85, 88, 23, 18],
        Hit::Next => [108, 88, 22, 18],
        Hit::Eject => [136, 89, 22, 16],
        Hit::Seek => [16, 72, 248, 10],
        Hit::Volume => [107, 57, 68, 13],
        Hit::Shuffle => [164, 89, 47, 15],
        Hit::Repeat => [210, 89, 28, 15],
        Hit::Eq => [219, 58, 23, 12],
        Hit::Pl => [242, 58, 23, 12],
        Hit::EqClose | Hit::PlClose => [264, 3, 9, 9],
        Hit::EqOn => [14, 18, 26, 12],
        Hit::EqPresets => [217, 18, 44, 12],
        Hit::EqBand(i) => [78 + 18 * u32::from(i), 38, 14, 63],
        Hit::PlScroll => [260, 20, 8, PL_H - 58],
    }
}

pub struct View<'a> {
    pub title: &'a str,
    pub position_ms: u64,
    pub duration_ms: u64,
    /// 0..100
    pub volume: f32,
    pub playing: bool,
    pub shuffle: bool,
    pub repeat: bool,
    pub stereo: bool,
    pub eq_open: bool,
    pub pl_open: bool,
    pub pressed: Option<Hit>,
    /// Letters the title has moved by.
    pub scroll: usize,
}

/// A rectangle of a sheet and where its corner goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Part {
    pub sheet: Sheet,
    pub src: [u32; 4],
    pub at: (u32, u32),
}

fn part(sheet: Sheet, x: u32, y: u32, w: u32, h: u32, at: (u32, u32)) -> Part {
    Part {
        sheet,
        src: [x, y, w, h],
        at,
    }
}

/// The cell of `c` in the 5x6 text sheet; what it lacks is the blank one.
fn cell(c: char) -> (u32, u32) {
    let find = |row: &str| {
        row.chars()
            .position(|r| Some(r) == c.to_uppercase().next())
            .map(|i| i as u32)
    };
    if let Some(i) = find("ABCDEFGHIJKLMNOPQRSTUVWXYZ\"@") {
        (i, 0)
    } else if let Some(i) = find("0123456789…\u{2e}:()-'!_+\\/[]^&%,=$#") {
        (i, 1)
    } else if let Some(i) = find("ÅÖÄ?*") {
        (i, 2)
    } else {
        (30, 0)
    }
}

pub fn parts(v: &View) -> Vec<Part> {
    use Sheet::*;
    let down = |hit| v.pressed == Some(hit);
    let button = |sheet, x, y, hit, pressed_y| {
        let [ax, ay, w, h] = area(hit);
        part(sheet, x, if down(hit) { pressed_y } else { y }, w, h, (ax, ay))
    };
    let mut out = vec![
        part(Main, 0, 0, SIZE.0, SIZE.1, (0, 0)),
        part(Titlebar, 27, 0, SIZE.0, 14, (0, 0)),
        button(Titlebar, 0, 0, Hit::Menu, 9),
        button(Titlebar, 9, 0, Hit::Minimize, 9),
        button(Titlebar, if down(Hit::Shade) { 9 } else { 0 }, 18, Hit::Shade, 18),
        button(Titlebar, 18, 0, Hit::Close, 9),
        button(Cbuttons, 0, 0, Hit::Prev, 18),
        button(Cbuttons, 23, 0, Hit::Play, 18),
        button(Cbuttons, 46, 0, Hit::Pause, 18),
        button(Cbuttons, 69, 0, Hit::Stop, 18),
        button(Cbuttons, 92, 0, Hit::Next, 18),
        button(Cbuttons, 114, 0, Hit::Eject, 16),
    ];
    let lit = |on: bool| if on { 30 } else { 0 };
    out.push(button(Shufrep, 28, lit(v.shuffle), Hit::Shuffle, lit(v.shuffle) + 15));
    out.push(button(Shufrep, 0, lit(v.repeat), Hit::Repeat, lit(v.repeat) + 15));
    let row = |open: bool| if open { 73 } else { 61 };
    let (eq, pl) = (row(v.eq_open), row(v.pl_open));
    out.push(button(Shufrep, if down(Hit::Eq) { 46 } else { 0 }, eq, Hit::Eq, eq));
    out.push(button(Shufrep, if down(Hit::Pl) { 69 } else { 23 }, pl, Hit::Pl, pl));

    out.push(part(Posbar, 0, 0, 248, 10, (16, 72)));
    if v.duration_ms > 0 {
        let done = (v.position_ms as f32 / v.duration_ms as f32).clamp(0.0, 1.0);
        let x = if down(Hit::Seek) { 278 } else { 248 };
        out.push(part(Posbar, x, 0, 29, 10, (16 + (done * 219.0).round() as u32, 72)));
    }

    let level = v.volume.clamp(0.0, 100.0) / 100.0;
    let knob = |hit| if down(hit) { 0 } else { 15 };
    out.push(part(Volume, 0, 15 * (level * 27.0).round() as u32, 68, 13, (107, 57)));
    out.push(part(
        Volume,
        knob(Hit::Volume),
        422,
        14,
        11,
        (107 + (level * 51.0).round() as u32, 58),
    ));
    // balance is not ours to change, it stays centred
    out.push(part(Balance, 9, 0, 38, 13, (177, 57)));
    out.push(part(Balance, 15, 422, 14, 11, (189, 58)));

    out.push(part(Playpaus, if v.playing { 0 } else { 9 }, 0, 9, 9, (26, 28)));
    out.push(part(Monoster, 29, if v.stereo { 12 } else { 0 }, 27, 12, (212, 41)));
    out.push(part(Monoster, 0, if v.stereo { 0 } else { 12 }, 29, 12, (239, 41)));

    let seconds = (v.position_ms / 1000).min(99 * 60 + 59) as u32;
    let (m, s) = (seconds / 60, seconds % 60);
    for (digit, x) in [(m / 10, 48), (m % 10, 60), (s / 10, 78), (s % 10, 90)] {
        out.push(part(Numbers, digit * 9, 0, 9, 13, (x, 26)));
    }

    let mut letters: Vec<char> = v.title.chars().collect();
    if letters.len() > TITLE_CELLS {
        letters.extend(TITLE_GAP.chars());
        let by = v.scroll % letters.len();
        letters.rotate_left(by);
    }
    for (i, &c) in letters.iter().take(TITLE_CELLS).enumerate() {
        let (col, row) = cell(c);
        out.push(part(Text, col * 5, row * 6, 5, 6, (111 + i as u32 * 5, 27)));
    }
    out
}

/// The row of the 19 pixel graph each of its 113 columns passes through.
pub fn eq_curve(levels_mb: &[i32; 10]) -> [u8; 113] {
    std::array::from_fn(|x| {
        let at = x as f32 * 9.0 / 112.0;
        let i = (at as usize).min(8);
        let mb = levels_mb[i] as f32 + (levels_mb[i + 1] - levels_mb[i]) as f32 * (at - i as f32);
        ((1200.0 - mb) / 2400.0 * 18.0).round().clamp(0.0, 18.0) as u8
    })
}

pub fn eq_parts(levels_mb: &[i32; 10], on: bool, pressed: Option<Hit>) -> Vec<Part> {
    use Sheet::Eqmain;
    let down = |hit| pressed == Some(hit);
    let mut out = vec![
        part(Eqmain, 0, 0, SIZE.0, SIZE.1, (0, 0)),
        part(Eqmain, 0, 134, SIZE.0, 14, (0, 0)),
        part(Eqmain, 0, if down(Hit::EqClose) { 125 } else { 116 }, 9, 9, (264, 3)),
        part(Eqmain, if on { 69 } else { 10 }, 119, 26, 12, (14, 18)),
        part(Eqmain, 36, 119, 32, 12, (40, 18)),
        part(
            Eqmain,
            224,
            if down(Hit::EqPresets) { 176 } else { 164 },
            44,
            12,
            (217, 18),
        ),
        part(Eqmain, 0, 294, 113, 19, (86, 17)),
    ];
    let curve = eq_curve(levels_mb);
    let mut last = curve[0];
    for (x, &row) in curve.iter().enumerate() {
        // fills the gap a steep step would leave
        let (from, to) = if last < row {
            (last + 1, row)
        } else if last > row {
            (row, last - 1)
        } else {
            (row, row)
        };
        for y in from..=to {
            out.push(part(
                Eqmain,
                115,
                294 + u32::from(y),
                1,
                1,
                (86 + x as u32, 17 + u32::from(y)),
            ));
        }
        last = row;
    }
    // the preamp stays in the middle, the app sets that level itself
    let sliders = std::iter::once((21, 0, false)).chain(
        levels_mb
            .iter()
            .enumerate()
            .map(|(i, &mb)| (78 + 18 * i as u32, mb, down(Hit::EqBand(i as u8)))),
    );
    for (x, mb, held) in sliders {
        let v = ((mb + 1200) as f32 / 2400.0).clamp(0.0, 1.0);
        let frame = (v * 27.0).round() as u32;
        out.push(part(
            Eqmain,
            13 + frame % 14 * 15,
            164 + frame / 14 * 65,
            14,
            63,
            (x, 38),
        ));
        let y = 38 + ((1.0 - v) * 52.0).round() as u32;
        out.push(part(Eqmain, 0, if held { 176 } else { 164 }, 11, 11, (x + 1, y)));
    }
    out
}

/// The playlist's frame; `scroll` is how far down the list is, 0 to 1.
pub fn pl_parts(scroll: f32, close_down: bool) -> Vec<Part> {
    use Sheet::Pledit;
    let mut out: Vec<Part> = (0..9).map(|i| part(Pledit, 127, 0, 25, 20, (25 + 25 * i, 0))).collect();
    out.extend([
        part(Pledit, 0, 0, 25, 20, (0, 0)),
        part(Pledit, 26, 0, 100, 20, (87, 0)),
        part(Pledit, 153, 0, 25, 20, (250, 0)),
    ]);
    for i in 0..4 {
        out.push(part(Pledit, 0, 42, 12, 29, (0, 20 + 29 * i)));
        out.push(part(Pledit, 31, 42, 20, 29, (255, 20 + 29 * i)));
    }
    out.push(part(Pledit, 0, 72, 125, 38, (0, PL_H - 38)));
    out.push(part(Pledit, 126, 72, 150, 38, (125, PL_H - 38)));
    let y = 20 + (scroll.clamp(0.0, 1.0) * (PL_H - 76) as f32).round() as u32;
    out.push(part(Pledit, 52, 53, 8, 18, (260, y)));
    if close_down {
        out.push(part(Pledit, 52, 42, 9, 9, (264, 3)));
    }
    out
}
