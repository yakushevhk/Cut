use rustcut::model::*;
use rustcut::render::ffmpeg::ExportConfig;
use rustcut::render::ffmpeg::render_preview_ppm;

fn main() {
    let kinds = EffectKind::all_video();
    let mut failures = Vec::new();
    for kind in kinds {
        let mut project = Project::new("t", "t", 320, 180, 30.0);
        let mut a = Clip::new_media(
            "a",
            "examples/showcase/shot_a.mp4",
            AssetType::Video,
            0.0,
            2.0,
        );
        a.effects.push(Effect {
            id: "e".into(),
            kind: kind.clone(),
            enabled: true,
            params: serde_json::Value::Null,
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
            clips: vec![a],
        });
        if project.validate().is_err() {
            failures.push(format!("{kind:?}: validate"));
            continue;
        }
        match render_preview_ppm(&project, 1.0, &ExportConfig::default()) {
            Ok(ppm) if ppm.len() > 1000 => {}
            Ok(_) => failures.push(format!("{kind:?}: tiny output")),
            Err(e) => failures.push(format!("{kind:?}: {e}")),
        }
    }
    if failures.is_empty() {
        println!("ALL VIDEO EFFECTS RENDER OK");
    } else {
        for f in &failures {
            println!("FAIL {f}");
        }
        println!("{} failures", failures.len());
    }
}
