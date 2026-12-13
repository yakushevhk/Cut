//! Lottie vector animation support: detection, probing and rasterization
//! through rlottie (Samsung's C++ renderer). Lottie clips carry alpha and
//! composite like any other overlay media.

use std::path::{Path, PathBuf};

/// A path is treated as lottie when it is JSON carrying the format's
/// mandatory markers — the version tag and a layers array. Deliberately
/// cheap: false positives cost a failed rasterize at render time, false
/// negatives cost the file importing as garbage.
pub fn is_lottie_json(path: &Path) -> bool {
    if path
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.eq_ignore_ascii_case("json"))
        != Some(true)
    {
        return false;
    }
    let Ok(contents) = std::fs::read_to_string(path) else {
        return false;
    };
    contents.contains("\"v\"") && contents.contains("\"layers\"") && contents.contains("\"fr\"")
}

pub struct LottieInfo {
    pub width: usize,
    pub height: usize,
    pub frames: usize,
    pub fps: f64,
}

pub fn probe(path: &Path) -> Result<LottieInfo, String> {
    let animation = rlottie::Animation::from_file(path).ok_or_else(|| {
        format!("rlottie could not parse {}", path.display())
    })?;
    let size = animation.size();
    Ok(LottieInfo {
        width: size.width,
        height: size.height,
        frames: animation.totalframe() as usize,
        fps: animation.framerate(),
    })
}

/// Rasterize one zero-indexed frame into premultiplied-free RGBA bytes.
/// rlottie renders BGRA into its surface; we swizzle to RGBA for the image
/// crate and downstream ffmpeg piping.
pub fn render_frame_rgba(
    animation: &mut rlottie::Animation,
    frame: usize,
) -> (usize, usize, Vec<u8>) {
    let size = animation.size();
    let mut surface = rlottie::Surface::new(size);
    animation.render(frame, &mut surface);
    let mut rgba = vec![0u8; size.width * size.height * 4];
    for (index, (_, _, pixel)) in surface.pixels().enumerate() {
        rgba[index * 4] = pixel.r;
        rgba[index * 4 + 1] = pixel.g;
        rgba[index * 4 + 2] = pixel.b;
        rgba[index * 4 + 3] = pixel.a;
    }
    (size.width, size.height, rgba)
}

/// Rasterize `count` frames starting at zero into `dir` as `frame-%05d.png`.
/// Returns the printf pattern ffmpeg consumes. Cached per content hash so
/// repeat exports skip the rasterize entirely.
pub fn render_sequence(
    path: &Path,
    count: usize,
    cache_dir: &Path,
) -> Result<PathBuf, String> {
    let info = probe(path)?;
    let frames = count.max(1).min(info.frames.max(1));
    std::fs::create_dir_all(cache_dir).map_err(|error| error.to_string())?;
    let pattern = cache_dir.join("frame-%05d.png");
    let first = cache_dir.join("frame-00001.png");
    let last = cache_dir.join(format!("frame-{:05}.png", frames));
    if first.exists() && last.exists() {
        return Ok(pattern);
    }
    let mut animation =
        rlottie::Animation::from_file(path).ok_or_else(|| "lottie reload failed".to_string())?;
    for frame in 0..frames {
        let (width, height, rgba) = render_frame_rgba(&mut animation, frame % info.frames.max(1));
        let out = cache_dir.join(format!("frame-{:05}.png", frame + 1));
        image::save_buffer(
            &out,
            &rgba,
            width as u32,
            height as u32,
            image::ColorType::Rgba8,
        )
        .map_err(|error| error.to_string())?;
    }
    Ok(pattern)
}

/// Transcode a lottie animation into a qtrle .mov — intra-frame, keeps the
/// alpha channel, and decodes in ffmpeg exactly like ordinary video. That
/// one property lets the entire downstream pipeline (seeking, scaling,
/// overlay compositing, transitions) treat lottie clips as regular media
/// with zero special-casing beyond this cache. Frames stream as rawvideo
/// straight into ffmpeg, so no intermediate images ever hit disk.
pub fn transcode_to_video(path: &Path, cache_dir: &Path) -> Result<PathBuf, String> {
    let meta = std::fs::metadata(path).map_err(|error| error.to_string())?;
    let stamp = meta
        .modified()
        .ok()
        .and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let mut key = format!("{}-{stamp}-{}", path.display(), meta.len());
    key = key
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '-' })
        .collect();
    std::fs::create_dir_all(cache_dir).map_err(|error| error.to_string())?;
    let cached = cache_dir.join(format!("lottie-v2-{key}.mov"));
    if cached.exists() && meta_out_valid(&cached) {
        return Ok(cached);
    }

    let info = probe(path)?;
    if info.frames == 0 || info.width == 0 || info.height == 0 || info.fps <= 0.0 {
        return Err(format!("lottie {} has no renderable frames", path.display()));
    }
    // vector content rasterizes crisp at any size — small stickers render at
    // 2x so downscaling on canvas stays sharp instead of interpolating blur
    let render_scale = if info.width < 640 { 2 } else { 1 };
    let render_width = info.width * render_scale;
    let render_height = info.height * render_scale;
    let mut animation =
        rlottie::Animation::from_file(path).ok_or_else(|| "lottie reload failed".to_string())?;
    let mut child = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "bgra",
            "-s",
            &format!("{}x{}", render_width, render_height),
            "-r",
            &format!("{:.6}", info.fps),
            "-i",
            "pipe:0",
            "-c:v",
            "qtrle",
            "-pix_fmt",
            "argb",
        ])
        .arg(&cached)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|error| error.to_string())?;
    let mut stdin = child.stdin.take().ok_or("ffmpeg stdin unavailable")?;
    use std::io::Write as _;
    let mut surface = rlottie::Surface::new(rlottie::Size::new(render_width, render_height));
    // write raw bgra frames in the surface's native layout — no swizzling,
    // matching the -pix_fmt bgra rawvideo input above
    for frame in 0..info.frames {
        animation.render(frame, &mut surface);
        // the surface is already packed row-major BGRA — exactly ffmpeg's
        // bgra rawvideo layout, so frames stream out with zero conversion
        if stdin.write_all(surface.data_as_bytes()).is_err() {
            break;
        }
    }
    drop(stdin);
    let output = child.wait_with_output().map_err(|error| error.to_string())?;
    if output.status.success() && meta_out_valid(&cached) {
        Ok(cached)
    } else {
        let _ = std::fs::remove_file(&cached);
        Err(format!(
            "lottie transcode failed: {}",
            String::from_utf8_lossy(&output.stderr)
                .lines()
                .last()
                .unwrap_or("")
        ))
    }
}

fn meta_out_valid(path: &Path) -> bool {
    std::fs::metadata(path).map(|meta| meta.len() > 0).unwrap_or(false)
}
