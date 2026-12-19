//! Copies saved songs into the Music folder with their tags.

use base64::Engine;
use lofty::config::WriteOptions;
use lofty::file::TaggedFileExt;
use lofty::picture::{Picture, PictureType};
use lofty::tag::{Accessor, Tag, TagExt};
use ogg::writing::{PacketWriteEndInfo, PacketWriter};
use std::fs;
use std::path::{Path, PathBuf};
use symphonia::core::codecs::CodecParameters;
use symphonia::core::codecs::audio::well_known::CODEC_ID_OPUS;
use symphonia::core::formats::TrackType;
use symphonia::core::formats::probe::Hint;
use symphonia::core::io::MediaSourceStream;

const RESERVED: [&str; 4] = ["CON", "PRN", "AUX", "NUL"];

fn is_reserved(stem: &str) -> bool {
    let up = stem.trim_end().to_uppercase();
    RESERVED.contains(&up.as_str())
        || (up.len() == 4
            && (up.starts_with("COM") || up.starts_with("LPT"))
            && matches!(up.as_bytes()[3], b'1'..=b'9'))
}

fn without_topic(artist: &str) -> &str {
    artist.strip_suffix(" - Topic").unwrap_or(artist).trim()
}

/// "Artist - Title.ext", safe as a file name on Linux and Windows.
pub fn export_name(title: &str, artist: &str, ext: &str) -> String {
    let by = without_topic(artist);
    let whole = if by.is_empty() {
        title.to_string()
    } else {
        format!("{by} - {title}")
    };
    let whole: String = whole
        .chars()
        .map(|c| {
            if matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    // Linux takes 255 bytes a name: 200 leaves room for the extension
    let mut cut = whole.trim().len().min(200);
    let whole = whole.trim();
    while !whole.is_char_boundary(cut) {
        cut -= 1;
    }
    let mut name = whole[..cut].to_string();
    if name.is_empty() {
        name = "_".into();
    }
    let stem_len = name.find('.').unwrap_or(name.len());
    if is_reserved(&name[..stem_len]) {
        name.insert(stem_len, '_');
    }
    format!("{name}.{ext}")
}

/// A WebM's Opus sound is the same as in a plain .opus file, which players take.
pub fn export_extension(ext: &str) -> String {
    if ext.eq_ignore_ascii_case("webm") {
        "opus".into()
    } else {
        ext.to_lowercase()
    }
}

/// A picture as the FLAC picture block Ogg files keep (base64) in METADATA_BLOCK_PICTURE; None unless JPEG or PNG.
pub fn picture_block(image: &[u8]) -> Option<String> {
    let mime = if image.starts_with(&[0xFF, 0xD8]) && image.len() > 3 {
        "image/jpeg"
    } else if image.starts_with(b"\x89PNG") {
        "image/png"
    } else {
        return None;
    };
    let mut b = Vec::with_capacity(image.len() + 64);
    for n in [3, mime.len() as u32] {
        b.extend(n.to_be_bytes());
    }
    b.extend(mime.as_bytes());
    for n in [0, 0, 0, 24, 0, image.len() as u32] {
        b.extend(n.to_be_bytes());
    }
    b.extend(image);
    Some(base64::engine::general_purpose::STANDARD.encode(b))
}

/// A folder already called Spotifry is used as it is.
fn export_dir(music: &Path) -> PathBuf {
    if music.file_name().is_some_and(|n| n == "Spotifry") {
        music.to_path_buf()
    } else {
        music.join("Spotifry")
    }
}

fn extension(p: &Path) -> String {
    p.extension()
        .map(|e| e.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The copy of a saved song already in the Music folder, or None when it was never copied (or deleted).
pub fn copied_file(music: &Path, saved: &Path, title: &str, artist: &str) -> Option<PathBuf> {
    let ext = extension(saved);
    [export_extension(&ext), ext]
        .iter()
        .map(|e| export_dir(music).join(export_name(title, artist, e)))
        .find(|p| p.is_file())
}

/// Copies a saved song into `music`/Spotifry, where other players and file managers see it. A .webm becomes .opus;
/// the other types get title, artist and cover written inside. If tagging fails the file is copied as it is.
/// A song already copied is not copied again and a file is never overwritten. None when the copy could not be made.
pub fn export_to_music(music: &Path, saved: &Path, title: &str, artist: &str, cover: Option<&Path>) -> Option<PathBuf> {
    if !saved.is_file() {
        return None;
    }
    let dir = export_dir(music);
    fs::create_dir_all(&dir).ok()?;
    let ext = extension(saved);
    let image = cover.and_then(|c| fs::read(c).ok()).filter(|i| i.len() < 8_000_000);
    let remuxed = ext
        .eq_ignore_ascii_case("webm")
        .then(|| remux_webm(saved, title, artist, image.as_deref()))
        .flatten();
    let target_ext = if remuxed.is_some() {
        export_extension(&ext)
    } else {
        ext.clone()
    };
    let target = dir.join(export_name(title, artist, &target_ext));
    // the same artist and title counts as the same song
    if target.exists() {
        return Some(target);
    }
    let mut part = target.clone().into_os_string();
    part.push(".part");
    let part = PathBuf::from(part);
    let result = (|| -> std::io::Result<()> {
        match &remuxed {
            Some(bytes) => fs::write(&part, bytes)?,
            None => {
                fs::copy(saved, &part)?;
                if tag_file(&part, title, artist, image.as_deref()).is_err() {
                    fs::copy(saved, &part)?;
                }
            }
        }
        fs::rename(&part, &target)
    })();
    match result {
        Ok(()) => Some(target),
        Err(_) => {
            let _ = fs::remove_file(&part);
            None
        }
    }
}

fn tag_file(path: &Path, title: &str, artist: &str, image: Option<&[u8]>) -> Result<(), Box<dyn std::error::Error>> {
    let mut file = lofty::read_from_path(path)?;
    let kind = file.primary_tag_type();
    if file.primary_tag().is_none() {
        file.insert_tag(Tag::new(kind));
    }
    let tag = file.primary_tag_mut().ok_or("no tag")?;
    tag.set_title(title.to_string());
    tag.set_artist(without_topic(artist).to_string());
    if let Some(img) = image {
        let mut pic = Picture::from_reader(&mut &img[..])?;
        pic.set_pic_type(PictureType::CoverFront);
        tag.push_picture(pic);
    }
    tag.save_to_path(path, WriteOptions::default())?;
    Ok(())
}

/// Samples at 48 kHz in one Opus packet, from its TOC byte.
fn opus_samples(p: &[u8]) -> Option<u64> {
    let toc = *p.first()?;
    let cfg = toc >> 3;
    let frame: u64 = match cfg {
        0..=11 => [480, 960, 1920, 2880][(cfg % 4) as usize],
        12..=15 => [480, 960][(cfg % 2) as usize],
        _ => [120, 240, 480, 960][(cfg % 4) as usize],
    };
    let frames = match toc & 3 {
        0 => 1,
        1 | 2 => 2,
        _ => u64::from(p.get(1)? & 0x3F),
    };
    Some(frame * frames)
}

/// The Opus packets of a WebM written as an Ogg Opus file with tags; None on any problem.
fn remux_webm(path: &Path, title: &str, artist: &str, image: Option<&[u8]>) -> Option<Vec<u8>> {
    let mss = MediaSourceStream::new(Box::new(fs::File::open(path).ok()?), Default::default());
    let mut hint = Hint::new();
    hint.with_extension("webm");
    let mut format = symphonia::default::get_probe()
        .probe(&hint, mss, Default::default(), Default::default())
        .ok()?;
    let track = format.default_track(TrackType::Audio)?;
    let track_id = track.id;
    let CodecParameters::Audio(params) = track.codec_params.as_ref()? else {
        return None;
    };
    if params.codec != CODEC_ID_OPUS {
        return None;
    }
    let head = params.extra_data.as_ref()?.to_vec();
    if head.len() < 19 || !head.starts_with(b"OpusHead") {
        return None;
    }
    let pre_skip = u64::from(u16::from_le_bytes([head[10], head[11]]));

    let mut tags = Vec::new();
    tags.extend(b"OpusTags");
    let mut comments = vec![format!("TITLE={title}"), format!("ARTIST={}", without_topic(artist))];
    if let Some(p) = image.and_then(picture_block) {
        comments.push(format!("METADATA_BLOCK_PICTURE={p}"));
    }
    tags.extend(("Spotifry".len() as u32).to_le_bytes());
    tags.extend(b"Spotifry");
    tags.extend((comments.len() as u32).to_le_bytes());
    for c in &comments {
        tags.extend((c.len() as u32).to_le_bytes());
        tags.extend(c.as_bytes());
    }

    let mut out = Vec::new();
    let mut w = PacketWriter::new(&mut out);
    let serial = 0x5350_4F54;
    w.write_packet(head, serial, PacketWriteEndInfo::EndPage, 0).ok()?;
    w.write_packet(tags, serial, PacketWriteEndInfo::EndPage, 0).ok()?;
    let mut granule = pre_skip;
    let mut pending: Option<(Box<[u8]>, u64)> = None;
    while let Some(pk) = format.next_packet().ok()? {
        if pk.track_id != track_id {
            continue;
        }
        granule += opus_samples(&pk.data)?;
        if let Some((data, g)) = pending.replace((pk.data, granule)) {
            w.write_packet(data.into_vec(), serial, PacketWriteEndInfo::NormalPacket, g)
                .ok()?;
        }
    }
    let (data, g) = pending?;
    w.write_packet(data.into_vec(), serial, PacketWriteEndInfo::EndStream, g)
        .ok()?;
    Some(out)
}
