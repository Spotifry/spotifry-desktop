//! The playing song's real sound as a short label.

/// The most a lossy format (Opus, AAC, MP3, Vorbis) carries.
pub const MAX_LOSSY_KBPS: u32 = 512;

/// "Opus 160 kbps", "Lossless" or "Hi-Res Lossless". Never "Hi-Res" on a lossy song; None when the codec is unknown.
pub fn quality_label(
    codec: Option<&str>,
    bitrate_bps: Option<f64>,
    rate: Option<u32>,
    bits: Option<u32>,
) -> Option<String> {
    let c = codec?.to_lowercase();
    if c == "flac" || c == "alac" {
        let deep = bits.is_some_and(|b| b > 16) || rate.unwrap_or(0) > 48_000;
        return Some(if deep { "Hi-Res Lossless" } else { "Lossless" }.into());
    }
    let name = match c.as_str() {
        "opus" => "Opus",
        "aac" => "AAC",
        "mp3" => "MP3",
        "vorbis" => "Vorbis",
        _ => return None,
    };
    // a lossy song is never that high: a bigger figure is another file's, so only the name shows
    let kbps = bitrate_bps
        .filter(|b| *b > 0.0)
        .map(|b| ((b + 500.0) / 1000.0) as u32)
        .filter(|k| *k <= MAX_LOSSY_KBPS);
    Some(match kbps {
        Some(k) => format!("{name} {k} kbps"),
        None => name.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lossy_shows_the_codec_and_rounded_bitrate() {
        assert_eq!(
            quality_label(Some("opus"), Some(159_800.0), Some(48_000), None).as_deref(),
            Some("Opus 160 kbps")
        );
        assert_eq!(
            quality_label(Some("aac"), Some(128_000.0), Some(44_100), None).as_deref(),
            Some("AAC 128 kbps")
        );
    }

    #[test]
    fn a_lossy_figure_that_high_is_another_files() {
        assert_eq!(
            quality_label(Some("opus"), Some(1_603_000.0), Some(48_000), None).as_deref(),
            Some("Opus")
        );
        assert_eq!(
            quality_label(Some("opus"), Some(512_000.0), Some(48_000), None).as_deref(),
            Some("Opus 512 kbps")
        );
        assert_eq!(
            quality_label(Some("opus"), None, Some(48_000), None).as_deref(),
            Some("Opus")
        );
    }

    #[test]
    fn lossless_is_hi_res_only_above_cd() {
        let l = |b, r, bits| quality_label(Some("flac"), Some(b), Some(r), bits);
        assert_eq!(l(900_000.0, 44_100, None).as_deref(), Some("Lossless"));
        assert_eq!(l(2_000_000.0, 96_000, None).as_deref(), Some("Hi-Res Lossless"));
        assert_eq!(l(1_600_000.0, 44_100, Some(24)).as_deref(), Some("Hi-Res Lossless"));
        assert_eq!(l(1_600_000.0, 44_100, Some(16)).as_deref(), Some("Lossless"));
    }

    #[test]
    fn unknown_is_none() {
        assert_eq!(quality_label(None, None, None, None), None);
        assert_eq!(quality_label(Some("pcm_s16le"), Some(1.0), Some(44_100), None), None);
    }
}
