//! Metadata parsing and format curation for `yt-dlp --dump-single-json` output.

use std::collections::BTreeMap;

use bloodlust_link::protocol::{MediaFormat, MediaInfo, TroubleKind};
use serde::Deserialize;

use crate::trouble::{Result, trouble};

/// Standard quality tiers shown in the interactive picker when available.
const HEIGHT_TIERS: &[u32] = &[2160, 1440, 1080, 720, 480, 360];

#[derive(Debug, Deserialize)]
struct RawInfo {
    title: Option<String>,
    ext: Option<String>,
    filesize: Option<u64>,
    filesize_approx: Option<u64>,
    #[serde(default)]
    formats: Vec<RawFormat>,
}

#[derive(Debug, Deserialize)]
struct RawFormat {
    height: Option<u32>,
    ext: Option<String>,
    vcodec: Option<String>,
    acodec: Option<String>,
    filesize: Option<u64>,
    filesize_approx: Option<u64>,
    tbr: Option<f64>,
}

impl RawFormat {
    fn has_video(&self) -> bool {
        self.vcodec.as_deref().is_some_and(|v| v != "none")
    }

    fn has_audio(&self) -> bool {
        self.acodec.as_deref().is_some_and(|a| a != "none")
    }

    fn estimated_size(&self) -> Option<u64> {
        self.filesize.or(self.filesize_approx)
    }

    fn clean_ext(&self) -> Option<String> {
        let ext = self.ext.as_deref()?.trim().to_ascii_lowercase();
        (!ext.is_empty() && ext.chars().all(|c| c.is_ascii_alphanumeric())).then_some(ext)
    }
}

/// Parses raw `yt-dlp --dump-single-json` bytes into selectable formats.
pub(super) fn parse_info(raw_json: &[u8], has_ffmpeg: bool) -> Result<Option<MediaInfo>> {
    let parsed: RawInfo = serde_json::from_slice(raw_json).map_err(|err| {
        trouble(
            TroubleKind::Unable,
            format!("invalid yt-dlp metadata: {err}"),
        )
    })?;

    let formats = build_formats(&parsed, has_ffmpeg);
    if formats.is_empty() {
        return Ok(None);
    }

    let title = sanitize_title(parsed.title.as_deref().unwrap_or("video"));
    Ok(Some(MediaInfo { title, formats }))
}

fn sanitize_title(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|ch| match ch {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = collapsed.trim_matches(['.', ' ']);
    if trimmed.is_empty() {
        "video".to_owned()
    } else {
        trimmed.chars().take(120).collect()
    }
}

fn build_formats(info: &RawInfo, has_ffmpeg: bool) -> Vec<MediaFormat> {
    let mut best_audio_size: Option<u64> = None;
    let mut best_audio_tbr: f64 = -1.0;
    let mut heights: BTreeMap<u32, Option<u64>> = BTreeMap::new();
    let mut single_file_tiers: BTreeMap<u32, (String, Option<u64>)> = BTreeMap::new();
    let mut best_combined: Option<(String, Option<u64>)> = None;
    let mut any_video = false;

    for format in &info.formats {
        if format.has_audio() && !format.has_video() {
            let tbr = format.tbr.unwrap_or(0.0);
            if tbr >= best_audio_tbr {
                best_audio_tbr = tbr;
                best_audio_size = format.estimated_size().or(best_audio_size);
            }
        }
        if format.has_video() {
            any_video = true;
            if format.has_audio()
                && let Some(ext) = format.clean_ext()
            {
                let size = format.estimated_size();
                let replace = match &best_combined {
                    None => true,
                    Some((cur_ext, cur_size)) => {
                        (ext == "mp4" && cur_ext != "mp4") || (ext == *cur_ext && size > *cur_size)
                    }
                };
                if replace {
                    best_combined = Some((ext, size));
                }
            }
            if let Some(height) = format.height {
                if has_ffmpeg || format.has_audio() {
                    let size = format.estimated_size();
                    heights
                        .entry(height)
                        .and_modify(|existing| {
                            if size > *existing {
                                *existing = size;
                            }
                        })
                        .or_insert(size);
                }
                if format.has_audio()
                    && let Some(ext) = format.clean_ext()
                {
                    let size = format.estimated_size();
                    single_file_tiers
                        .entry(height)
                        .and_modify(|(cur_ext, cur_size)| {
                            let prefer_new = (ext == "mp4" && cur_ext != "mp4")
                                || (ext == *cur_ext && size > *cur_size);
                            if prefer_new {
                                cur_ext.clone_from(&ext);
                                *cur_size = size;
                            }
                        })
                        .or_insert((ext, size));
                }
            }
        }
    }

    let mut out = Vec::new();
    if !any_video && !info.formats.is_empty() {
        let size = best_audio_size.or(info.filesize).or(info.filesize_approx);
        if has_ffmpeg {
            for (label, ext) in [
                ("Audio (M4A)", "m4a"),
                ("Audio (MP3)", "mp3"),
                ("Audio (Opus)", "opus"),
            ] {
                out.push(MediaFormat {
                    label: label.to_owned(),
                    selector: "bestaudio/best".to_owned(),
                    ext: ext.to_owned(),
                    size,
                    audio_only: true,
                });
            }
        } else {
            let ext = info
                .ext
                .as_deref()
                .map(str::to_ascii_lowercase)
                .filter(|e| !e.is_empty() && e.chars().all(|c| c.is_ascii_alphanumeric()))
                .unwrap_or_else(|| "m4a".to_owned());
            out.push(MediaFormat {
                label: "Best audio".to_owned(),
                selector: format!("bestaudio[ext={ext}]/bestaudio/best"),
                ext,
                size,
                audio_only: false,
            });
        }
        return out;
    }

    let top_single = single_file_tiers
        .values()
        .next_back()
        .or(best_combined.as_ref());
    if !has_ffmpeg && !info.formats.is_empty() && top_single.is_none() {
        return out;
    }
    let best_ext = if has_ffmpeg {
        "mp4".to_owned()
    } else if let Some((ext, _)) = top_single {
        ext.clone()
    } else {
        info.ext
            .as_deref()
            .map(str::to_ascii_lowercase)
            .filter(|e| !e.is_empty() && e.chars().all(|c| c.is_ascii_alphanumeric()))
            .unwrap_or_else(|| "mp4".to_owned())
    };
    let top_size = if has_ffmpeg {
        heights
            .values()
            .next_back()
            .copied()
            .flatten()
            .map(|video| video.saturating_add(best_audio_size.unwrap_or(0)))
            .or(info.filesize)
            .or(info.filesize_approx)
    } else {
        top_single
            .and_then(|(_, size)| *size)
            .or(info.filesize)
            .or(info.filesize_approx)
    };

    out.push(MediaFormat {
        label: if has_ffmpeg {
            "Best quality (MP4)".to_owned()
        } else {
            format!("Best single-file quality ({})", best_ext.to_ascii_uppercase())
        },
        selector: if has_ffmpeg {
            "bestvideo[ext=mp4]+bestaudio[ext=m4a]/bestvideo[vcodec^=avc]+bestaudio[acodec^=mp4a]/best[ext=mp4]/bestvideo+bestaudio/best".to_owned()
        } else {
            format!("best[ext={best_ext}]")
        },
        ext: best_ext,
        size: top_size,
        audio_only: false,
    });

    if has_ffmpeg {
        for &tier in HEIGHT_TIERS {
            if let Some(video_size) = heights.get(&tier).copied() {
                let total =
                    video_size.map(|video| video.saturating_add(best_audio_size.unwrap_or(0)));
                out.push(MediaFormat {
                    label: format!("{tier}p MP4"),
                    selector: format!(
                        "bestvideo[height<={tier}][ext=mp4]+bestaudio[ext=m4a]/bestvideo[height<={tier}][vcodec^=avc]+bestaudio[acodec^=mp4a]/best[height<={tier}][ext=mp4]/bestvideo[height<={tier}]+bestaudio/best[height<={tier}]"
                    ),
                    ext: "mp4".to_owned(),
                    size: total,
                    audio_only: false,
                });
            }
        }
        out.push(MediaFormat {
            label: "Best quality (MKV)".to_owned(),
            selector: "bestvideo+bestaudio/best".to_owned(),
            ext: "mkv".to_owned(),
            size: top_size,
            audio_only: false,
        });
        for (label, ext) in [
            ("Audio only (M4A)", "m4a"),
            ("Audio only (MP3)", "mp3"),
            ("Audio only (Opus)", "opus"),
        ] {
            out.push(MediaFormat {
                label: label.to_owned(),
                selector: "bestaudio/best".to_owned(),
                ext: ext.to_owned(),
                size: best_audio_size,
                audio_only: true,
            });
        }
    } else {
        for &tier in HEIGHT_TIERS {
            if let Some((ext, size)) = single_file_tiers.get(&tier) {
                out.push(MediaFormat {
                    label: format!("{tier}p ({})", ext.to_ascii_uppercase()),
                    selector: format!("best[height<={tier}][ext={ext}]"),
                    ext: ext.clone(),
                    size: *size,
                    audio_only: false,
                });
            }
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_windows_unsafe_titles() {
        assert_eq!(
            sanitize_title("Episode 01: A/B? <Test>* \"Final\"..."),
            "Episode 01 A B Test Final"
        );
        assert_eq!(sanitize_title("   ...   "), "video");
    }

    #[test]
    fn curates_formats_with_bundled_ffmpeg() {
        let info = RawInfo {
            title: Some("Sample".to_owned()),
            ext: Some("mp4".to_owned()),
            filesize: None,
            filesize_approx: None,
            formats: vec![
                RawFormat {
                    height: Some(1080),
                    ext: Some("mp4".to_owned()),
                    vcodec: Some("avc1".to_owned()),
                    acodec: Some("none".to_owned()),
                    filesize: Some(10_000_000),
                    filesize_approx: None,
                    tbr: Some(3000.0),
                },
                RawFormat {
                    height: Some(720),
                    ext: Some("mp4".to_owned()),
                    vcodec: Some("avc1".to_owned()),
                    acodec: Some("none".to_owned()),
                    filesize: Some(5_000_000),
                    filesize_approx: None,
                    tbr: Some(1500.0),
                },
                RawFormat {
                    height: None,
                    ext: Some("m4a".to_owned()),
                    vcodec: Some("none".to_owned()),
                    acodec: Some("mp4a".to_owned()),
                    filesize: Some(1_000_000),
                    filesize_approx: None,
                    tbr: Some(128.0),
                },
            ],
        };
        let formats = build_formats(&info, true);
        let labels: Vec<&str> = formats.iter().map(|f| f.label.as_str()).collect();
        assert_eq!(
            labels,
            vec![
                "Best quality (MP4)",
                "1080p MP4",
                "720p MP4",
                "Best quality (MKV)",
                "Audio only (M4A)",
                "Audio only (MP3)",
                "Audio only (Opus)",
            ]
        );
        assert_eq!(formats.get(1).and_then(|f| f.size), Some(11_000_000));
    }

    #[test]
    fn no_ffmpeg_matches_actual_container_extension() {
        let info = RawInfo {
            title: Some("WebM Only".to_owned()),
            ext: Some("webm".to_owned()),
            filesize: None,
            filesize_approx: None,
            formats: vec![RawFormat {
                height: Some(720),
                ext: Some("webm".to_owned()),
                vcodec: Some("vp9".to_owned()),
                acodec: Some("opus".to_owned()),
                filesize: Some(4_000_000),
                filesize_approx: None,
                tbr: Some(1200.0),
            }],
        };
        let formats = build_formats(&info, false);
        assert_eq!(formats.len(), 2);
        assert_eq!(formats.first().map(|f| f.ext.as_str()), Some("webm"));
        assert_eq!(
            formats.first().map(|f| f.selector.as_str()),
            Some("best[ext=webm]")
        );
        assert_eq!(formats.get(1).map(|f| f.ext.as_str()), Some("webm"));
        assert_eq!(
            formats.get(1).map(|f| f.selector.as_str()),
            Some("best[height<=720][ext=webm]")
        );
    }

    #[test]
    fn no_ffmpeg_omits_single_file_choice_when_only_separate_streams_exist() {
        let info = RawInfo {
            title: Some("Separate Streams".to_owned()),
            ext: Some("mp4".to_owned()),
            filesize: None,
            filesize_approx: None,
            formats: vec![
                RawFormat {
                    height: Some(1080),
                    ext: Some("mp4".to_owned()),
                    vcodec: Some("avc1".to_owned()),
                    acodec: Some("none".to_owned()),
                    filesize: Some(10_000_000),
                    filesize_approx: None,
                    tbr: Some(3000.0),
                },
                RawFormat {
                    height: None,
                    ext: Some("m4a".to_owned()),
                    vcodec: Some("none".to_owned()),
                    acodec: Some("mp4a".to_owned()),
                    filesize: Some(1_000_000),
                    filesize_approx: None,
                    tbr: Some(128.0),
                },
            ],
        };
        assert_eq!(build_formats(&info, false), [] as [MediaFormat; 0]);
    }
}
