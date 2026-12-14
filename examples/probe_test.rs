fn main() {
    let p = std::path::PathBuf::from("/home/ubuntu/repos/rustcut/examples/demo/skyline.mp4");
    match rustcut::media::probe_media_lenient(&p) {
        Ok(info) => println!("ok duration={} v={:?} a={:?}", info.duration, info.video_codec.is_some(), info.audio_codec.is_some()),
        Err(e) => println!("err {:?}", e),
    }
}
