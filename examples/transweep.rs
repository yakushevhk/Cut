use rustcut::model::*;
use rustcut::render::ffmpeg::render_preview_ppm;
use rustcut::render::ffmpeg::ExportConfig;

fn clip(id: &str, path: &str, start: f64, dur: f64) -> Clip {
    let mut c = Clip::new_media(id, path, AssetType::Video, start, dur);
    c.name = id.into();
    c
}

fn main() {
    let kinds = [
        TransitionKind::FadeBlack, TransitionKind::FadeWhite, TransitionKind::Dissolve,
        TransitionKind::WipeLeft, TransitionKind::WipeRight, TransitionKind::WipeUp, TransitionKind::WipeDown,
        TransitionKind::SlideLeft, TransitionKind::SlideRight, TransitionKind::SlideUp, TransitionKind::SlideDown,
        TransitionKind::CircleOpen, TransitionKind::CircleClose, TransitionKind::CircleCrop,
        TransitionKind::RectCrop, TransitionKind::Distance, TransitionKind::Radial,
        TransitionKind::SmoothLeft, TransitionKind::SmoothRight, TransitionKind::SmoothUp, TransitionKind::SmoothDown,
        TransitionKind::VertOpen, TransitionKind::VertClose, TransitionKind::HorzOpen, TransitionKind::HorzClose,
        TransitionKind::Pixelize, TransitionKind::DiagTl, TransitionKind::DiagTr, TransitionKind::DiagBl, TransitionKind::DiagBr,
    ];
    let mut failures = Vec::new();
    for kind in kinds {
        let mut project = Project::new("t", "t", 320, 180, 30.0);
        let mut a = clip("a", "examples/showcase/shot_a.mp4", 0.0, 2.0);
        a.transition_out = Some(Transition { id: "tr".into(), kind, duration: 1.0, alignment: TransitionAlignment::Center });
        let b = clip("b", "examples/showcase/shot_b.mp4", 2.0, 2.0);
        project.tracks.push(Track {
            id: "v".into(), name: "v".into(), kind: TrackKind::Video,
            muted: false, visible: true, solo: false, locked: false,
            volume: 1.0, volume_keyframes: Vec::new(), ducking: 0.0, height: 42.0,
            clips: vec![a, b],
        });
        if project.validate().is_err() { failures.push(format!("{kind:?}: validate")); continue; }
        match render_preview_ppm(&project, 2.0, &ExportConfig::default()) {
            Ok(ppm) if ppm.len() > 1000 => {}
            Ok(_) => failures.push(format!("{kind:?}: tiny output")),
            Err(e) => failures.push(format!("{kind:?}: {e}")),
        }
    }
    if failures.is_empty() { println!("ALL 30 TRANSITIONS RENDER OK"); }
    else { for f in &failures { println!("FAIL {f}"); } println!("{} failures", failures.len()); }
}
