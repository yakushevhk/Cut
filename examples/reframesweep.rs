//! Applies auto-reframe analysis to /tmp/reframe.project.json and writes the
//! keyframed project back — the manual end-to-end verification helper for
//! the feature (not part of the regression suite).
use rustcut::model::Project;

fn main() {
    let path = std::env::args().nth(1).expect("project path");
    let out = std::env::args().nth(2).expect("output path");
    let mut project = Project::load_json(&path).expect("load");
    let target = project.canvas.width as f64 / project.canvas.height as f64;
    for track in project.tracks.iter_mut() {
        for clip in track.clips.iter_mut() {
            if clip.asset.media_type != rustcut::model::AssetType::Video {
                continue;
            }
            let centers = rustcut::reframe::analyze_motion_centers(clip, project.frame_rate)
                .expect("analyze");
            let info = rustcut::media::probe_media(&clip.asset.path).expect("probe");
            let tracks = rustcut::reframe::reframe_keyframes(
                &centers,
                info.width.unwrap(),
                info.height.unwrap(),
                target,
            )
            .expect("keyframes");
            clip.keyframes.retain(|t| !t.property.starts_with("crop."));
            clip.keyframes.extend(tracks);
            println!("reframed {} ({} samples)", clip.id, centers.len());
        }
    }
    project.save_json(&out).expect("save");
}
