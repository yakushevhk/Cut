// quick timing harness
fn main() {
    let project = rustcut::model::Project::load_json(std::path::Path::new(
        "examples/showcase/showcase.project.json",
    ))
    .expect("load");
    let config = rustcut::render::ffmpeg::ExportConfig {
        preview_scale: 0.5,
        ..Default::default()
    };
    for time in [1.0, 2.0, 5.0] {
        let start = std::time::Instant::now();
        let _ = rustcut::render::ffmpeg::render_preview_ppm(&project, time, &config);
        println!("t={time}: {}ms", start.elapsed().as_millis());
    }
}
