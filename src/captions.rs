//! Caption parsing, writing, and generation helpers.
//!
//! SRT and WebVTT parse/serialize, plus the chunking logic that turns
//! whisper.cpp word-level transcripts into styled caption clips
//! (tiktok-style word chunks or karaoke one-clip-per-word timing).
//! Caption timing here is authoritative — imported files and generated
//! clips both round-trip through the same `Caption` representation.

#[derive(Debug, Clone, PartialEq)]
pub struct Caption {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

/// Sort captions and resolve overlaps for a single non-overlapping text track.
///
/// Caption files often contain overlapping cues. The editing timeline cannot
/// represent those overlaps on one track, so a later cue's overlapped prefix
/// is clipped to the previous cue end. Fully nested or extremely short cues
/// are dropped rather than shifted unboundedly into the future.
pub fn normalize_overlaps(captions: &mut Vec<Caption>) {
    captions.sort_by(|left, right| {
        left.start
            .partial_cmp(&right.start)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| {
                left.end
                    .partial_cmp(&right.end)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
    });
    let mut normalized = Vec::with_capacity(captions.len());
    let mut occupied_end = f64::NEG_INFINITY;
    for mut caption in captions.drain(..) {
        if !caption.start.is_finite() || !caption.end.is_finite() {
            continue;
        }
        if caption.start < occupied_end {
            caption.start = occupied_end;
        }
        if caption.end - caption.start <= 0.05 {
            continue;
        }
        occupied_end = caption.end;
        normalized.push(caption);
    }
    *captions = normalized;
}

pub fn parse_srt(input: &str) -> Vec<Caption> {
    let normalized = input.replace("\r\n", "\n").replace('\r', "\n");
    let mut captions = Vec::new();
    for block in normalized.split("\n\n") {
        let mut lines = block.lines().filter(|line| !line.trim().is_empty());
        let first = lines.next().unwrap_or("");
        let timing = if first.contains("-->") {
            first
        } else {
            lines.next().unwrap_or("")
        };
        let Some((start, end)) = timing.split_once("-->") else {
            continue;
        };
        let Some(start) = parse_srt_time(start.trim()) else {
            continue;
        };
        let end_part = end.split_whitespace().next().unwrap_or("");
        let Some(end) = parse_srt_time(end_part) else {
            continue;
        };
        let text = lines.collect::<Vec<_>>().join("\n");
        if end > start && !text.trim().is_empty() {
            captions.push(Caption {
                start,
                end,
                text: text.trim().to_owned(),
            });
        }
    }
    captions
}

fn parse_srt_time(input: &str) -> Option<f64> {
    let (hours, rest) = input.split_once(':')?;
    let (minutes, seconds) = rest.split_once(':')?;
    let seconds = seconds.replace(',', ".");
    Some(
        hours.trim().parse::<f64>().ok()? * 3600.0
            + minutes.trim().parse::<f64>().ok()? * 60.0
            + seconds.trim().parse::<f64>().ok()?,
    )
}

pub fn write_srt(captions: &[Caption]) -> String {
    let mut output = String::new();
    for (index, caption) in captions.iter().enumerate() {
        output.push_str(&format!(
            "{}\n{} --> {}\n{}\n\n",
            index + 1,
            format_srt_time(caption.start),
            format_srt_time(caption.end),
            caption.text
        ));
    }
    output
}

fn format_srt_time(time: f64) -> String {
    let milliseconds = (time.max(0.0) * 1000.0).round() as u64;
    let hours = milliseconds / 3_600_000;
    let minutes = (milliseconds % 3_600_000) / 60_000;
    let seconds = (milliseconds % 60_000) / 1000;
    let millis = milliseconds % 1000;
    format!("{hours:02}:{minutes:02}:{seconds:02},{millis:03}")
}

pub fn parse_vtt(input: &str) -> Vec<Caption> {
    let normalized = input.replace("\r\n", "\n").replace('\r', "\n");
    let mut captions = Vec::new();
    for block in normalized.split("\n\n") {
        let mut lines = block.lines().filter(|line| !line.trim().is_empty());
        let first = lines.next().unwrap_or("");
        if first.starts_with("WEBVTT") || first.starts_with("NOTE") {
            continue;
        }
        let timing = if first.contains("-->") {
            first
        } else {
            lines.next().unwrap_or("")
        };
        let Some((start, end)) = timing.split_once("-->") else {
            continue;
        };
        let Some(start) = parse_srt_time(start.trim()) else {
            continue;
        };
        let end_part = end.split_whitespace().next().unwrap_or("");
        let Some(end) = parse_srt_time(end_part) else {
            continue;
        };
        let text = lines.collect::<Vec<_>>().join("\n");
        if end > start && !text.trim().is_empty() {
            captions.push(Caption {
                start,
                end,
                text: text.trim().to_owned(),
            });
        }
    }
    captions
}

pub fn write_vtt(captions: &[Caption]) -> String {
    let mut output = "WEBVTT\n\n".to_string();
    for caption in captions {
        output.push_str(&format!(
            "{} --> {}\n{}\n\n",
            format_vtt_time(caption.start),
            format_vtt_time(caption.end),
            caption.text
        ));
    }
    output
}

fn format_vtt_time(time: f64) -> String {
    format_srt_time(time).replace(',', ".")
}


// SubStation Alpha (.ass/.ssa) — the styled caption format OpenCut and most
// editors use for karaoke/styled subtitles. Times are centisecond-based
// (h:mm:ss.cc); text carries inline override tags in braces and \N line
// breaks, both normalized here.
/// ASS/SSA parsing with Format-directed field mapping — the section's
/// column order is authoritative rather than hardcoded, because real-
/// world files permute the standard order. Override tags ({\pos...})
/// are stripped rather than interpreted: positioning metadata belongs
/// to the editing project, not the caption exchange layer.
pub fn parse_ass(input: &str) -> Vec<Caption> {
    let mut captions = Vec::new();
    let mut format: Vec<String> = Vec::new();
    for line in input.lines() {
        let line = line.trim_end();
        if let Some(rest) = line.strip_prefix("Format:") {
            format = rest
                .split(',')
                .map(|field| field.trim().to_lowercase())
                .collect();
            continue;
        }
        let Some(rest) = line.strip_prefix("Dialogue:") else {
            continue;
        };
        // dialogue fields are comma-separated but the text field itself may
        // contain commas, so split at most format-len times
        let fields: Vec<&str> = if format.len() > 1 {
            rest.splitn(format.len(), ',').collect()
        } else {
            // conventional order: layer,start,end,style,name,marginl,marginr,
            // marginv,effect,text
            rest.splitn(10, ',').collect()
        };
        let index_of = |name: &str, fallback: usize| -> usize {
            format
                .iter()
                .position(|field| field == name)
                .unwrap_or(fallback)
        };
        let start_idx = index_of("start", 1);
        let end_idx = index_of("end", 2);
        let text_idx = index_of("text", 9);
        if fields.len() <= start_idx.max(end_idx).max(text_idx) {
            continue;
        }
        let Some(start) = parse_ass_time(fields[start_idx].trim()) else {
            continue;
        };
        let Some(end) = parse_ass_time(fields[end_idx].trim()) else {
            continue;
        };
        let raw = fields[text_idx].trim();
        // strip override blocks {\...} and convert hard line breaks
        let mut text = String::new();
        let mut depth = 0usize;
        for ch in raw.chars() {
            match ch {
                '{' => depth += 1,
                '}' => depth = depth.saturating_sub(1),
                _ if depth == 0 => text.push(ch),
                _ => {}
            }
        }
        let text = text.replace("\\N", "\n").replace("\\n", "\n").replace("\\h", " ");
        if end > start && !text.trim().is_empty() {
            captions.push(Caption {
                start,
                end,
                text: text.trim().to_owned(),
            });
        }
    }
    captions
}

fn parse_ass_time(input: &str) -> Option<f64> {
    let (hours, rest) = input.split_once(':')?;
    let (minutes, seconds) = rest.split_once(':')?;
    Some(
        hours.trim().parse::<f64>().ok()? * 3600.0
            + minutes.trim().parse::<f64>().ok()? * 60.0
            + seconds.trim().parse::<f64>().ok()?,
    )
}

pub fn write_ass(captions: &[Caption]) -> String {
    let mut output = String::from(
        "[Script Info]\nScriptType: v4.00+\nWrapStyle: 0\nScaledBorderAndShadow: yes\n\n\
         [V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
         Style: Default,Arial,42,&H00FFFFFF,&H000000FF,&H00000000,&H64000000,0,0,0,0,100,100,0,0,1,2,1,2,10,10,40,1\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    );
    for caption in captions {
        let text = caption.text.replace('\n', "\\N");
        output.push_str(&format!(
            "Dialogue: 0,{},{},Default,,0,0,0,,{}\n",
            format_ass_time(caption.start),
            format_ass_time(caption.end),
            text
        ));
    }
    output
}

fn format_ass_time(time: f64) -> String {
    let centiseconds = (time.max(0.0) * 100.0).round() as u64;
    let hours = centiseconds / 360_000;
    let minutes = (centiseconds % 360_000) / 6000;
    let seconds = (centiseconds % 6000) / 100;
    let centis = centiseconds % 100;
    format!("{hours}:{minutes:02}:{seconds:02}.{centis:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_srt_blocks() {
        let captions = parse_srt(
            "1\n00:00:01,000 --> 00:00:02,500\nHello\nworld\n\n2\n00:00:03,000 --> 00:00:04,000\nNext",
        );
        assert_eq!(captions.len(), 2);
        assert_eq!(captions[0].start, 1.0);
        assert_eq!(captions[0].end, 2.5);
        assert_eq!(captions[0].text, "Hello\nworld");
    }

    #[test]
    fn parses_and_writes_vtt_blocks() {
        let captions = parse_vtt(
            "WEBVTT

1
00:00:01.000 --> 00:00:02.500 align:center
Hello

00:00:03.000 --> 00:00:04.000
Next",
        );
        assert_eq!(captions.len(), 2);
        assert_eq!(captions[0].start, 1.0);
        assert_eq!(captions[0].end, 2.5);
        assert_eq!(captions[0].text, "Hello");
        let written = write_vtt(&captions);
        assert!(written.starts_with("WEBVTT"));
        assert!(written.contains("00:00:01.000 --> 00:00:02.500"));
    }
}
