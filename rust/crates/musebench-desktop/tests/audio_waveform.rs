//! Original owned source read plus native waveform decoders; never opens an audio output device.
#![allow(dead_code)]
#[path = "../src/work_video_aac.rs"]
mod aac;
#[path = "../src/work_video_audio.rs"]
mod audio;
#[path = "../src/work_video_container.rs"]
mod container;
#[path = "../src/work_video_footage.rs"]
mod footage;
#[path = "../src/work_video_matroska.rs"]
mod matroska;
#[path = "../src/work_movie_opus.rs"]
mod movie_opus;
#[path = "../src/work_motion_h264.rs"]
mod h264;
#[path = "../src/work_media_probe.rs"]
mod media_probe;
#[path = "../src/work_audio_waveform.rs"]
mod waveform;
use musebench_core::work::waveform::{Decoded, Recipe};
use musebench_platform::{
    ordinary_admission::{OrdinaryLaunchIntent, UnverifiedOwnerClaim},
    ordinary_profile::{OrdinaryProfile, OrdinaryWorkLibrary, WorkSaveError},
    process::OrdinaryWorker,
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
};
#[test]
fn saved_source_waveforms_match_original_recipes_without_audio_device() {
    let target = fs::canonicalize(std::env::var_os("CARGO_TARGET_DIR").unwrap()).unwrap();
    let s = target.to_str().unwrap();
    let target = Path::new(s.strip_prefix(r"\\?\").unwrap_or(s));
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).unwrap();
    let root = target.join(format!(
        "work-waveform-{}",
        nonce.iter().map(|v| format!("{v:02x}")).collect::<String>()
    ));
    fs::create_dir(&root).unwrap();
    let path = root.join("profile");
    let intent = OrdinaryLaunchIntent::parse(
        &[
            "--ordinary-code".into(),
            "--new-native-data-dir".into(),
            path.to_str().unwrap().into(),
        ],
        UnverifiedOwnerClaim {
            generation: Some("waveform-offline"),
            capability: Some(&"a".repeat(64)),
        },
    )
    .unwrap();
    let profile =
        Arc::new(OrdinaryProfile::create(intent.profile_request(), intent.scope()).unwrap());
    OrdinaryWorker::initialize_new_workspace(profile.clone()).unwrap();
    let original = |mode| {
        let out = Command::new("node")
            .arg(
                PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("../../../test/fixtures/native-work-waveform.mjs"),
            )
            .arg(&path)
            .arg(mode)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()
    };
    let oracle = original("seed");
    let id = oracle["itemId"].as_str().unwrap();
    let mut library = OrdinaryWorkLibrary::open(profile).unwrap();
    library.list("", None, None).unwrap();
    library.document(id, 0, 0, 0).unwrap();
    let mut proof = Vec::new();
    let mut failures = Vec::new();
    let rows = oracle["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 11);
    for (index, row) in rows.iter().enumerate() {
        // The expanded cohort spans two inspector pages. Exercise the actual view authority.
        if index != 0 && index % 10 == 0 {
            library.document(id, 0, 0, index / 10).unwrap();
        }
        let clip = row["clipId"].as_str().unwrap();
        for recipe in [Recipe::SourceFirstChannel, Recipe::ManagedMono] {
            if row["bytes"].as_u64().unwrap() > 32 * 1024 * 1024
                && recipe == Recipe::SourceFirstChannel
            {
                assert!(library
                    .read_video_waveform_stream(
                        id,
                        0,
                        clip,
                        recipe,
                        || true,
                        |_, _, _, _| -> Result<Decoded, WorkSaveError> {
                            panic!("Source inspector exceeded its input bound")
                        }
                    )
                    .is_err());
                continue;
            }
            let outcome = library.read_video_waveform_stream(
                id,
                0,
                clip,
                recipe,
                || true,
                |b, t, n, r| {
                    waveform::decode_file(b, t, n, r, &|| true).map_err(|e| {
                        eprintln!("{e}");
                        WorkSaveError::Compatibility
                    })
                },
            );
            let result = match outcome {
                Ok(v) => v,
                Err(e) => {
                    failures.push(format!("{clip} {recipe:?}: {e:?}"));
                    continue;
                }
            };
            assert!(result.matches(id, 0, clip));
            assert!(!result.matches(id, 1, clip));
            assert_eq!(result.asset_id, row["assetId"]);
            assert_eq!(result.hash, row["hash"]);
            assert!(
                (result.decoded.duration_seconds - row["seconds"].as_f64().unwrap()).abs() < 0.05
            );
            assert!(!result.decoded.truncated);
            assert_eq!(
                result.decoded.channels,
                u32::try_from(row["channels"].as_u64().unwrap()).unwrap()
            );
            let vorbis = matches!(
                row["type"].as_str(),
                Some("audio/ogg" | "video/webm" | "video/x-matroska")
            );
            if vorbis {
                let (sample_rate, frame_count) = match recipe {
                    Recipe::SourceFirstChannel => (
                        row["rate"].as_u64().unwrap(),
                        row["sourceFrames"].as_u64().unwrap(),
                    ),
                    Recipe::ManagedMono => (8000, row["monoFrames"].as_u64().unwrap()),
                };
                let actual_frames = (result.decoded.duration_seconds
                    * f64::from(result.decoded.sample_rate))
                .round() as u64;
                if u64::from(result.decoded.sample_rate) != sample_rate
                    || actual_frames != frame_count
                {
                    failures.push(format!("{clip} {recipe:?}: {actual_frames} frames at {} Hz vs {frame_count} at {sample_rate} Hz", result.decoded.sample_rate));
                }
            }
            let expected = if recipe == Recipe::SourceFirstChannel {
                &row["sourcePeaks"]
            } else {
                &row["monoPeaks"]
            };
            let mut max = 0f64;
            if let Some(expected) = expected.as_array() {
                if result.decoded.peaks.len() != expected.len() {
                    failures.push(format!(
                        "{clip} {recipe:?}: peak count {} vs {}, duration {}",
                        result.decoded.peaks.len(),
                        expected.len(),
                        result.decoded.duration_seconds
                    ));
                }
                for (a, b) in result.decoded.peaks.iter().zip(expected) {
                    max = max.max((f64::from(*a) - b.as_f64().unwrap()).abs());
                }
                if max
                    > if recipe == Recipe::SourceFirstChannel {
                        0.000001
                    } else if vorbis {
                        0.0001
                    } else {
                        0.04
                    }
                {
                    failures.push(format!(
                        "{clip} {recipe:?}: peak difference {max}, native {:?}, original {:?}",
                        &result.decoded.peaks[..5],
                        &expected[..5]
                    ));
                }
            }
            proof.push(serde_json::json!({"clip":clip,"recipe":format!("{recipe:?}"),"peaks":result.decoded.peaks.len(),"originalCompared":expected.is_array(),"maxDifference":if expected.is_array(){Some(max)}else{None},"duration":result.decoded.duration_seconds,"rate":result.decoded.sample_rate,"channels":result.decoded.channels}));
        }
    }
    library.document(id, 0, 0, 0).unwrap();
    check_vorbis_limits(&root);
    let reject =
        |_: &std::fs::File, _: &str, _: u64, _: Recipe| -> Result<Decoded, WorkSaveError> {
            panic!("Rejected source was decoded")
        };
    for (rev, clip) in [(1, "clip-stereo"), (0, "foreign")] {
        assert!(library
            .read_video_waveform_stream(id, rev, clip, Recipe::SourceFirstChannel, || true, reject)
            .is_err());
    }
    assert!(library
        .read_video_waveform_stream(
            id,
            0,
            "clip-stereo",
            Recipe::SourceFirstChannel,
            || false,
            reject
        )
        .is_err());
    assert!(waveform::decode(&[], "audio/wav", Recipe::ManagedMono, &|| true).is_err());
    assert!(waveform::decode(
        &vec![0; 32 * 1024 * 1024 + 1],
        "audio/wav",
        Recipe::ManagedMono,
        &|| true
    )
    .is_err());
    let calls = std::sync::atomic::AtomicUsize::new(0);
    assert!(library
        .read_video_waveform_stream(
            id,
            0,
            "clip-stereo",
            Recipe::ManagedMono,
            || true,
            |b, t, n, r| waveform::decode_file(b, t, n, r, &|| calls
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
                < 4)
            .map_err(|_| WorkSaveError::Compatibility)
        )
        .is_err());
    // The exact managed source remains write-excluded throughout the callback.
    let row = &oracle["rows"][0];
    let media = path
        .join("source-data/work/studio/assets")
        .join(id)
        .join("assets/originals")
        .join(format!("{}.wav", row["hash"].as_str().unwrap()));
    library
        .read_video_waveform_stream(
            id,
            0,
            "clip-stereo",
            Recipe::SourceFirstChannel,
            || true,
            |file, kind, len, recipe| {
                assert!(fs::OpenOptions::new().write(true).open(&media).is_err());
                waveform::decode_file(file, kind, len, recipe, &|| true)
                    .map_err(|_| WorkSaveError::Compatibility)
            },
        )
        .unwrap();
    // File size alone is not authority: reject a changed payload before handing out the held file.
    let original_bytes = fs::read(&media).unwrap();
    let mut altered = original_bytes.clone();
    altered[44] ^= 1;
    fs::write(&media, &altered).unwrap();
    let rejected = library
        .read_video_waveform_stream(
            id,
            0,
            "clip-stereo",
            Recipe::SourceFirstChannel,
            || true,
            reject,
        )
        .is_err();
    fs::write(&media, &original_bytes).unwrap();
    assert!(rejected);
    let calls = std::sync::atomic::AtomicUsize::new(0);
    assert!(library
        .read_video_waveform_stream(
            id,
            0,
            "clip-large",
            Recipe::ManagedMono,
            || calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 5,
            reject
        )
        .is_err());
    let still_current = std::sync::atomic::AtomicBool::new(true);
    assert!(library
        .read_video_waveform_stream(
            id,
            0,
            "clip-stereo",
            Recipe::SourceFirstChannel,
            || still_current.load(std::sync::atomic::Ordering::Acquire),
            |file, kind, len, recipe| {
                let result = waveform::decode_file(file, kind, len, recipe, &|| true)
                    .map_err(|_| WorkSaveError::Compatibility);
                still_current.store(false, std::sync::atomic::Ordering::Release);
                result
            }
        )
        .is_err());
    assert_eq!(
        Decoded::pool(
            &[0., 2., -0.5],
            8000,
            1,
            Recipe::ManagedMono,
            3. / 8000.,
            false,
            &|| true
        )
        .unwrap()
        .peaks,
        vec![0., 1., 0.5]
    );
    let short = Decoded::pool(
        &[0., 2., -0.5],
        8000,
        1,
        Recipe::SourceFirstChannel,
        3. / 8000.,
        false,
        &|| true,
    )
    .unwrap();
    assert_eq!(short.peaks.len(), 200);
    assert!(short.peaks.contains(&2.));
    drop(library);
    assert_eq!(original("verify")["unchanged"], true);
    fs::write(root.join("waveform-proof.json"),serde_json::to_vec_pretty(&serde_json::json!({"measurements":proof,"failures":failures,"manifest":oracle["manifest"],"ffmpegSha256":oracle["ffmpegSha256"],"coldReadbackUnchanged":true,"changedSourceRejected":true,"heldSourceWriteExcluded":true,"hashCancellation":true,"postDecodeCancellation":true,"outputDeviceOpened":false,"nativeAndFfmpegResamplersIdentical":false,"vorbis":{"sourcesCompared":4,"opusRejected":true,"malformedSetupRejected":true,"truncatedSourcesRejected":true,"overTwoHoursRejected":true,"cancelledReadsRejected":true,"truncatedAtSeconds":600}})).unwrap()).unwrap();
    assert!(failures.is_empty(), "{failures:#?}");
    assert_eq!(proof.len(), 21);
    let formats = compressed_soundtracks(&root);
    fs::write(
        root.join("soundtrack-proof.json"),
        serde_json::to_vec_pretty(&formats).unwrap(),
    )
    .unwrap();
}

fn check_vorbis_limits(root: &Path) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let decode = |name: &str, kind: &str| {
        let file = fs::File::open(root.join(name)).unwrap();
        waveform::decode_file(
            &file,
            kind,
            file.metadata().unwrap().len(),
            Recipe::ManagedMono,
            &|| true,
        )
    };
    for (name, kind) in [
        ("opus.ogg", "audio/ogg"),
        ("ogg.ogg", "video/webm"),
        ("webm.webm", "video/x-matroska"),
        ("mkv.mkv", "video/webm"),
    ] {
        assert!(decode(name, kind).is_err(), "{name} accepted as {kind}");
    }
    let mut movie = fs::read(root.join("webm.webm")).unwrap();
    fs::write(root.join("truncated.webm"), &movie[..movie.len() - 1]).unwrap();
    assert!(decode("truncated.webm", "video/webm").is_err());
    let pos = movie
        .windows(3)
        .position(|x| x == [0x44, 0x89, 0x88])
        .unwrap()
        + 3;
    movie[pos..pos + 8].copy_from_slice(&7_200_001_f64.to_be_bytes());
    fs::write(root.join("overlong.webm"), &movie).unwrap();
    assert!(decode("overlong.webm", "video/webm")
        .unwrap_err()
        .contains("two hours"));
    let mut malformed = fs::read(root.join("webm.webm")).unwrap();
    let pos = malformed.windows(3).position(|x| x == b"BCV").unwrap();
    malformed[pos + 5..pos + 8].fill(0xff);
    fs::write(root.join("invalid-setup.webm"), malformed).unwrap();
    assert!(decode("invalid-setup.webm", "video/webm")
        .unwrap_err()
        .contains("setup"));
    let mut ogg = fs::read(root.join("ogg.ogg")).unwrap();
    ogg.truncate(ogg.len() - 1);
    fs::write(root.join("truncated.ogg"), ogg).unwrap();
    assert!(decode("truncated.ogg", "audio/ogg").is_err());
    for (name, kind) in [("ogg.ogg", "audio/ogg"), ("webm.webm", "video/webm")] {
        let file = fs::File::open(root.join(name)).unwrap();
        let calls = AtomicUsize::new(0);
        let len = file.metadata().unwrap().len();
        assert!(
            waveform::decode_file(&file, kind, len, Recipe::ManagedMono, &|| calls
                .fetch_add(1, Ordering::Relaxed)
                < 15)
            .is_err()
        );
        assert!(calls.load(Ordering::Relaxed) >= 15);
        assert!(
            waveform::decode_file(&file, kind, len + 1, Recipe::ManagedMono, &|| true).is_err()
        );
    }
    let long = decode("long.ogg", "audio/ogg").unwrap();
    assert!(long.truncated && long.source_duration_seconds == 601.);
    assert_eq!(long.duration_seconds, 600.);
    assert_eq!(long.peaks.len(), 1000);
}

// Use the original generated assets in both the interactive and export mixers.
// Never create a speaker or microphone stream.
fn compressed_soundtracks(root: &Path) -> Vec<serde_json::Value> {
    use musebench_core::work::{
        document_print::source::{Media, Saved},
        video_export::Plan,
    };
    use std::time::{Duration, Instant};
    let mut results = Vec::new();
    for (ext, mime, kind) in [
        ("mp3", "audio/mpeg", "audio"),
        ("aac", "audio/aac", "audio"),
        ("ogg", "audio/ogg", "audio"),
        ("mov", "video/quicktime", "video"),
    ] {
        let name = if ext == "ogg" {
            "ogg.ogg".to_owned()
        } else {
            format!("source.{ext}")
        };
        let bytes = fs::read(root.join(&name)).unwrap();
        let (size, duration, thumbnail) = media_probe::probe(&bytes, ext, &|| true)
            .unwrap_or_else(|err| panic!("{ext} import: {err}"));
        assert_eq!(size.is_some(), kind == "video");
        assert_eq!(thumbnail.is_some(), size.is_some());
        assert!((2.95..3.1).contains(&duration));
        if ext == "ogg" {
            assert!(aac::vorbis::Audio::soundtrack(&bytes, 1024, &|| true).is_err());
            let mono = fs::read(root.join("ogg-mono.ogg")).unwrap();
            let decoded = aac::vorbis::Audio::soundtrack(&mono, 1024 * 1024, &|| true).unwrap();
            assert_eq!(
                (decoded.channels, decoded.rate, decoded.samples.len()),
                (1, 44100, 3 * 44100 * 2)
            );
            assert!(
                media_probe::probe(&fs::read(root.join("opus.ogg")).unwrap(), ext, &|| true)
                    .is_err()
            );
        }
        if ext != "mov" {
            assert!(
                media_probe::probe(&bytes, if ext == "aac" { "mp3" } else { "aac" }, &|| true)
                    .is_err()
            );
            assert!(media_probe::probe(&bytes[..bytes.len() - 1], ext, &|| true).is_err());
            assert!(media_probe::probe(&bytes, ext, &|| false).is_err());
        }
        let saved = Saved {
            document: serde_json::json!({"version":2,"kind":"video","data":{"timebase":30000,
            "tracks":[{"id":"music","gain":1,"clips":[{
                "assetId":"asset","kind":kind,"start":0,"duration":60000,"speed":1,
                "sourceIn":0,"audio":{"gain":1,"muted":false,"fadeIn":0,"fadeOut":0}
            }]}]}}),
            assets: [(
                "asset".into(),
                Media {
                    name,
                    media_type: mime.into(),
                    bytes,
                },
            )]
            .into(),
        };
        let _mta = h264::Mta::open().unwrap();
        let plan = Plan::audio_preview(&saved.document, 15000, 45000).unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        let preview = audio::Mix::preview(&saved, &plan, deadline, &|| true)
            .unwrap_or_else(|err| panic!("{ext} preview: {err}"));
        let export = audio::Mix::new(&saved, &plan, deadline, &|| true)
            .unwrap_or_else(|err| panic!("{ext} export: {err}"));
        let pcm = preview.samples(0, 1);
        assert_eq!(pcm.len(), 48000 * 4);
        assert!(
            pcm == export.samples(0, 1),
            "{ext} preview/export interval mismatch"
        );
        let frequencies = [0, 2].map(|ch| {
            let values = pcm
                .chunks_exact(4)
                .map(|frame| i16::from_le_bytes([frame[ch], frame[ch + 1]]))
                .collect::<Vec<_>>();
            values.windows(2).filter(|s| s[0] <= 0 && s[1] > 0).count()
        });
        assert!(
            frequencies[0].abs_diff(350) <= 2 && frequencies[1].abs_diff(1100) <= 2,
            "{ext} incorrect left/right frequencies {frequencies:?}"
        );
        results.push(serde_json::json!({"format":mime,"duration":duration,"size":size,"sampleFrames":pcm.len()/4,
            "previewMatchesExportMixer":true,"frequencies":frequencies,"outputDeviceOpened":false}));
    }
    results
}
