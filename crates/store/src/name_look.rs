//! How a playlist or artist name is drawn: plain text in a style, an own logo or the official one.

use model::Playlist;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum NameStyle {
    #[default]
    Classic,
    Brush,
    Gothic,
    Block,
    Outline,
    Script,
    Neon,
    Pixel,
}

impl NameStyle {
    pub const ALL: [NameStyle; 8] = [
        NameStyle::Classic,
        NameStyle::Brush,
        NameStyle::Gothic,
        NameStyle::Block,
        NameStyle::Outline,
        NameStyle::Script,
        NameStyle::Neon,
        NameStyle::Pixel,
    ];

    pub fn key(self) -> &'static str {
        match self {
            NameStyle::Classic => "classic",
            NameStyle::Brush => "brush",
            NameStyle::Gothic => "gothic",
            NameStyle::Block => "block",
            NameStyle::Outline => "outline",
            NameStyle::Script => "script",
            NameStyle::Neon => "neon",
            NameStyle::Pixel => "pixel",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            NameStyle::Classic => "Classic",
            NameStyle::Brush => "Brush",
            NameStyle::Gothic => "Gothic",
            NameStyle::Block => "Block",
            NameStyle::Outline => "Outline",
            NameStyle::Script => "Script",
            NameStyle::Neon => "Neon",
            NameStyle::Pixel => "Pixel",
        }
    }

    /// Unknown or missing key gives Classic.
    pub fn of(key: Option<&str>) -> NameStyle {
        Self::ALL.into_iter().find(|s| Some(s.key()) == key).unwrap_or_default()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameShow {
    Text,
    Own,
    Official,
}

impl NameShow {
    pub fn key(self) -> &'static str {
        match self {
            NameShow::Text => "text",
            NameShow::Own => "own",
            NameShow::Official => "official",
        }
    }

    pub fn of(key: Option<&str>) -> Option<NameShow> {
        [NameShow::Text, NameShow::Own, NameShow::Official]
            .into_iter()
            .find(|s| Some(s.key()) == key)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct NameLook {
    pub show: Option<NameShow>,
    pub style: NameStyle,
    pub logo_file: Option<String>,
    pub tint: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Shown {
    Text(NameStyle),
    Own { file: String, tint: bool },
    Official { tint: bool },
}

pub fn shown_for_playlist(l: &NameLook) -> Shown {
    match (&l.show, &l.logo_file) {
        (Some(NameShow::Own), Some(f)) => Shown::Own {
            file: f.clone(),
            tint: l.tint.unwrap_or(true),
        },
        _ => Shown::Text(l.style),
    }
}

/// The user's pick counts only for favourite artists; others always get the default.
pub fn shown_for_artist(look: Option<&NameLook>, favourite: bool, official_found: bool) -> Shown {
    let look = look.filter(|_| favourite);
    let style = look.map_or(NameStyle::Classic, |l| l.style);
    let official = || {
        if official_found {
            Shown::Official {
                tint: look.and_then(|l| l.tint).unwrap_or(false),
            }
        } else {
            Shown::Text(style)
        }
    };
    match look.and_then(|l| l.show) {
        Some(NameShow::Text) => Shown::Text(style),
        Some(NameShow::Own) => match look.and_then(|l| l.logo_file.clone()) {
            Some(file) => Shown::Own {
                file,
                tint: look.and_then(|l| l.tint).unwrap_or(true),
            },
            None => Shown::Text(style),
        },
        _ => official(),
    }
}

pub fn playlist_look(p: &Playlist) -> NameLook {
    NameLook {
        show: NameShow::of(p.name_show.as_deref()),
        style: NameStyle::of(p.name_style.as_deref()),
        logo_file: p.name_logo.clone(),
        tint: Some(p.logo_tint),
    }
}

fn flat(s: &str) -> String {
    s.replace(['\t', '\n', '\r'], " ")
}

pub fn encode_artist_names(m: &BTreeMap<String, NameLook>) -> String {
    m.iter()
        .map(|(k, l)| {
            let tint = match l.tint {
                Some(true) => "1",
                Some(false) => "0",
                None => "",
            };
            format!(
                "{}\t{}\t{}\t{}\t{}",
                flat(k),
                l.show.map_or("", NameShow::key),
                l.style.key(),
                flat(l.logo_file.as_deref().unwrap_or("")),
                tint
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn decode_artist_names(s: Option<&str>) -> BTreeMap<String, NameLook> {
    s.unwrap_or("")
        .lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.split('\t').collect();
            if f.len() != 5 || f[0].trim().is_empty() {
                return None;
            }
            let look = NameLook {
                show: NameShow::of(Some(f[1])),
                style: NameStyle::of(Some(f[2])),
                logo_file: Some(f[3]).filter(|x| !x.is_empty()).map(String::from),
                tint: match f[4] {
                    "1" => Some(true),
                    "0" => Some(false),
                    _ => None,
                },
            };
            Some((f[0].to_string(), look))
        })
        .collect()
}
