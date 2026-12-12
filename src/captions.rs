#[derive(Debug, Clone, PartialEq)]
pub struct Caption {
    pub start: f64,
    pub end: f64,
    pub text: String,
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
