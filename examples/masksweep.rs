use rustcut::model::*;
use rustcut::render::ffmpeg::ExportConfig;
use rustcut::render::ffmpeg::render_preview_ppm;

fn main() {
    use MaskKind::*;
    let kinds = [
        Rectangle, Ellipse, Linear, Mirror, Rounded, Star, Polygon, Heart, Diamond,
    ];
    let mut failures = Vec::new();
    for kind in kinds {
        for invert in [false, true] {
            let mut project = Project::new("t", "t", 320, 180, 30.0);
            let base = Clip::new_media(
                "base",
                "examples/showcase/shot_a.mp4",
                AssetType::Video,
                0.0,
                2.0,
            );
            let mut over = Clip::new_media(
                "over",
                "examples/showcase/shot_b.mp4",
                AssetType::Video,
                0.0,
                2.0,
            );
            over.mask = Some(Mask {
                kind,
                x: 0.25,
                y: 0.25,
                width: 0.5,
                height: 0.5,
                feather: 0.05,
                rotation_degrees: 15.0,
                points: vec![[0.2, 0.2], [0.8, 0.3], [0.5, 0.8]],
                invert,
            });
            project.tracks.push(Track {
                id: "v".into(),
                name: "v".into(),
                kind: TrackKind::Video,
                muted: false,
                visible: true,
                solo: false,
                locked: false,
                volume: 1.0,
                volume_keyframes: Vec::new(),
                ducking: 0.0,
                height: 42.0,
                clips: vec![base],
            });
            project.tracks.push(Track {
                id: "o".into(),
                name: "o".into(),
                kind: TrackKind::Video,
                muted: false,
                visible: true,
                solo: false,
                locked: false,
                volume: 1.0,
                volume_keyframes: Vec::new(),
                ducking: 0.0,
                height: 42.0,
                clips: vec![over],
            });
            if let Err(e) = project.validate() {
                failures.push(format!("{kind:?} inv={invert}: {e}"));
                continue;
            }
            match render_preview_ppm(&project, 1.0, &ExportConfig::default()) {
                Ok(ppm) if ppm.len() > 1000 => {}
                Ok(_) => failures.push(format!("{kind:?} inv={invert}: tiny output")),
                Err(e) => failures.push(format!("{kind:?} inv={invert}: {e}")),
            }
        }
    }
    if failures.is_empty() {
        println!("ALL MASK SHAPES x INVERT RENDER OK");
    } else {
        for f in &failures {
            println!("FAIL {f}");
        }
        println!("{} failures", failures.len());
    }
}
