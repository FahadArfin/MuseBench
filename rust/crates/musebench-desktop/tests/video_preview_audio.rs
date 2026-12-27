//! Standalone offline source/mixer/queue proof. Does not call Prepared::play or any device API.
#![allow(dead_code)]
// The video proxy imports the production export module by its crate path.
// This harness hosts the same footage and H.264 modules at crate root.
extern crate self as work_document_export;
#[path = "../src/work_audio_waveform.rs"]
mod waveform;
#[path = "../src/work_movie_opus.rs"]
mod movie_opus;
#[path = "../src/work_video_matroska.rs"]
mod matroska;
#[path = "../src/work_video_aac.rs"]
mod aac;
#[path = "../src/work_video_audio.rs"]
mod audio;
#[path = "../src/work_video_container.rs"]
mod container;
#[path = "../src/work_video_footage.rs"]
mod footage;
#[path = "../src/work_motion_h264.rs"]
mod h264;
#[path = "../src/work_video_preview_audio.rs"]
mod preview_audio;

#[path = "../src/work_video_fonts.rs"]
mod fonts;
#[path = "../src/work_video_text.rs"]
mod text;
#[path = "../src/work_video_still.rs"]
mod video;
#[path = "../src/work_video_export_speed_test.rs"]
mod export_speed_test;

#[path = "../src/work_video_playback_test.rs"]
mod playback_test;
