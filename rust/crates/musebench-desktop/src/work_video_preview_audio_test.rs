use super::*;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use musebench_platform::{
    ordinary_admission::{OrdinaryLaunchIntent, UnverifiedOwnerClaim},
    ordinary_profile::{OrdinaryProfile, OrdinaryWorkLibrary, WorkSaveError},
    process::OrdinaryWorker,
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
#[derive(Default)]
struct Offline {
    pcm: Vec<u8>,
    closed: bool,
    cleanup_error: bool,
    fail: bool,
    cancel: Option<Arc<AtomicBool>>,
    blocks: usize,
}
impl Sink for Offline {
    fn close(&mut self) -> Result<(), String> {
        self.closed = true;
        if self.cleanup_error {
            Err("Offline cleanup unconfirmed".into())
        } else {
            Ok(())
        }
    }
    fn ready(&mut self) -> Result<bool, String> {
        Ok(true)
    }
    fn submit(&mut self, pcm: Vec<u8>) -> Result<(), String> {
        assert!(pcm.len() <= 3840);
        if self.fail {
            return Err("Offline injected queue error".into());
        }
        self.pcm.extend(pcm);
        self.blocks += 1;
        if self.blocks == 3 {
            if let Some(c) = &self.cancel {
                c.store(false, Ordering::Release);
            }
        }
        Ok(())
    }
    fn position(&mut self) -> Result<u64, String> {
        Ok(self.pcm.len() as u64 / 4)
    }
    fn empty(&self) -> bool {
        true
    }
    fn wait(&self) {}
}
#[test]
fn original_saved_audio_mix_clock_cancel_and_cleanup_without_output_device() {
    let target = fs::canonicalize(std::env::var_os("CARGO_TARGET_DIR").unwrap()).unwrap();
    let text = target.to_str().unwrap();
    let target = Path::new(text.strip_prefix(r"\\?\").unwrap_or(text));
    let mut token = [0u8; 16];
    getrandom::fill(&mut token).unwrap();
    let root = target.join(format!(
        "work-audio-{}",
        token.iter().map(|v| format!("{v:02x}")).collect::<String>()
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
            generation: Some("audio-offline"),
            capability: Some(&"a".repeat(64)),
        },
    )
    .unwrap();
    let profile =
        Arc::new(OrdinaryProfile::create(intent.profile_request(), intent.scope()).unwrap());
    OrdinaryWorker::initialize_new_workspace(profile.clone()).unwrap();
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../test/fixtures/native-work-preview-audio.mjs");
    let result = Command::new("node")
        .arg(script)
        .arg(&path)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let oracle: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    let id = oracle["itemId"].as_str().unwrap();
    let start = oracle["start"].as_u64().unwrap();
    let end = oracle["end"].as_u64().unwrap();
    let mut library = OrdinaryWorkLibrary::open(profile.clone()).unwrap();
    library.list("", None, None).unwrap();
    library.document(id, 0, 0, 0).unwrap();
    let current = || true;
    let prepare = |saved: &Saved, a, b| {
        Prepared::from_saved(saved, a, b, &current).map_err(|_| WorkSaveError::Compatibility)
    };
    assert!(library
        .prepare_video_preview_audio(id, 1, start, current, prepare)
        .is_err());
    assert!(library
        .prepare_video_preview_audio(
            id,
            0,
            start,
            || false,
            |_, _, _| -> Result<(), WorkSaveError> { panic!("Cancelled source callback ran") }
        )
        .is_err());
    let prepared = library
        .prepare_video_preview_audio(id, 0, start, current, |saved, a, b| {
            assert_eq!(b, end);
            assert_eq!(saved.assets.len(), 1);
            let silent = Saved {
                document: {
                    let mut d = saved.document.clone();
                    for t in d["data"]["tracks"].as_array_mut().unwrap() {
                        t["muted"] = true.into();
                    }
                    d
                },
                assets: Default::default(),
            };
            assert!(!Prepared::from_saved(&silent, a, b, &current)
                .unwrap()
                .has_audio());
            assert!(Prepared::from_saved(saved, a, b, &|| false).is_err());
            prepare(saved, a, b)
        })
        .unwrap();
    assert!(prepared.has_audio());
    assert!(prepared.matches(id, 0));
    assert!(!prepared.matches(id, 1));
    drop(library); // PCM owns its data; playback cannot depend on the UI's library lock.
    let mut sink = Offline::default();
    let mut position = 0;
    assert_eq!(
        run(&prepared, &mut sink, &current, |n| {
            assert!(n >= position);
            position = n;
        }),
        PlaybackStatus::Completed
    );
    assert!(sink.closed);
    let expected = STANDARD.decode(oracle["pcm"].as_str().unwrap()).unwrap();
    assert_eq!(sink.pcm.len(), expected.len());
    assert_eq!(position, expected.len() as u64 / 4);
    let max_error = sink
        .pcm
        .chunks_exact(2)
        .zip(expected.chunks_exact(2))
        .map(|(a, b)| {
            (i32::from(i16::from_le_bytes(a.try_into().unwrap()))
                - i32::from(i16::from_le_bytes(b.try_into().unwrap())))
            .abs()
        })
        .max()
        .unwrap();
    let different: Vec<_> = sink
        .pcm
        .chunks_exact(2)
        .zip(expected.chunks_exact(2))
        .enumerate()
        .filter_map(|(i, (a, b))| {
            let a = i16::from_le_bytes(a.try_into().unwrap());
            let b = i16::from_le_bytes(b.try_into().unwrap());
            ((i32::from(a) - i32::from(b)).abs() > 1).then_some((i / 2, i % 2, a, b))
        })
        .take(8)
        .collect();
    assert!(max_error <= 1, "PCM quantization difference {max_error}; first differing frame/channel/actual/original: {different:?}");
    let active = Arc::new(AtomicBool::new(true));
    let mut cancelled = Offline {
        cancel: Some(active.clone()),
        ..Default::default()
    };
    assert_eq!(
        run(
            &prepared,
            &mut cancelled,
            &|| active.load(Ordering::Acquire),
            |_| {}
        ),
        PlaybackStatus::Stopped
    );
    assert!(cancelled.closed);
    assert_eq!(cancelled.blocks, 3);
    assert!(cancelled.pcm.len() < expected.len());
    let mut failed = Offline {
        fail: true,
        ..Default::default()
    };
    assert!(matches!(
        run(&prepared, &mut failed, &current, |_| {}),
        PlaybackStatus::Failed(_)
    ));
    assert!(failed.closed);
    let mut unknown = Offline {
        cleanup_error: true,
        ..Default::default()
    };
    assert!(matches!(
        run(&prepared, &mut unknown, &|| false, |_| {}),
        PlaybackStatus::CleanupUnconfirmed(_)
    ));
    assert!(unknown.closed);
    // Each speed case is a separate original-service document with a managed stereo source.
    let mut speed_library = OrdinaryWorkLibrary::open(profile).unwrap();
    speed_library.list("", None, None).unwrap();
    let mut speeds = Vec::new();
    for case in oracle["speedCases"].as_array().unwrap() {
        let id = case["itemId"].as_str().unwrap();
        let speed = case["speed"].as_f64().unwrap();
        speed_library.document(id, 0, 0, 0).unwrap();
        for offset in [0, 18000] {
            let prepared = speed_library
                .prepare_video_preview_audio(id, 0, offset, current, |saved, a, b| {
                    if offset == 0 {
                        let calls = std::sync::atomic::AtomicUsize::new(0);
                        assert!(Prepared::from_saved(saved, a, b, &|| calls
                            .fetch_add(1, Ordering::Relaxed)
                            < 20)
                        .is_err());
                        assert!(
                            calls.load(Ordering::Relaxed) > 20,
                            "Cancellation must reach the stretch search"
                        );
                    }
                    prepare(saved, a, b)
                })
                .unwrap();
            let mut output = Offline::default();
            assert_eq!(
                run(&prepared, &mut output, &current, |_| {}),
                PlaybackStatus::Completed
            );
            assert!(output.closed);
            let seconds = (45000 - offset) as f64 / 30000.;
            assert_eq!(
                output.pcm.len(),
                (seconds * RATE as f64).round() as usize * 4
            );
            let (left, rms) = tone_measure(&output.pcm, 0, 0.1, 0.3);
            let (right, _) = tone_measure(&output.pcm, 1, 0.1, 0.3);
            assert!(
                (left - 440.).abs() < 10.,
                "speed {speed} seek {offset}: left pitch {left}"
            );
            assert!(
                (right - 660.).abs() < 15.,
                "speed {speed} seek {offset}: right pitch {right}"
            );
            assert!(
                (2200.0..3300.0).contains(&rms),
                "speed {speed} seek {offset}: source/gain RMS {rms}"
            );
            if speed == 4. {
                let from = if offset == 0 { 1.15 } else { 0.55 };
                let (high, _) = tone_measure(&output.pcm, 0, from, from + 0.2);
                assert!(
                    (high - 880.).abs() < 20.,
                    "Source trim/speed mapping {speed} seek {offset}: {high}"
                );
            }
            speeds.push(serde_json::json!({"speed":speed,"seekTicks":offset,"frames":output.pcm.len()/4,"leftHz":left,"rightHz":right,"rms":rms}));
        }
    }
    drop(speed_library);
    let result = Command::new("node")
        .arg(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../../test/fixtures/native-work-preview-audio.mjs"),
        )
        .arg(&path)
        .arg("verify")
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let reopened: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(reopened.as_array().unwrap().len(), 6);
    for case in oracle["speedCases"].as_array().unwrap() {
        let row = reopened
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == case["itemId"])
            .unwrap();
        assert_eq!(row["revision"], 0);
        assert_eq!(row["speed"], case["speed"]);
    }
    fs::write(root.join("speed-proof.json"),serde_json::to_vec_pretty(&serde_json::json!({"speeds":speeds,"originalColdReopen":true,"outputDeviceOpened":false,"algorithm":"bounded stereo WSOLA","browserWaveformEquivalence":false})).unwrap()).unwrap();
    fs::write(root.join("offline-proof.json"),serde_json::to_vec_pretty(&serde_json::json!({"sourceRevision":0,"frames":position,"channels":2,"rate":RATE,"maxPcmDifference":max_error,"cancelledAfterBlocks":3,"sourceClosedBeforeMix":true,"outputDeviceOpened":false})).unwrap()).unwrap();
    println!("Offline source/audio proof: {}", root.display());
}

fn tone_measure(pcm: &[u8], channel: usize, from: f64, to: f64) -> (f64, f64) {
    let start = (from * RATE as f64) as usize;
    let end = (to * RATE as f64) as usize;
    assert!(end * 4 <= pcm.len());
    let at = |frame: usize| {
        f64::from(i16::from_le_bytes(
            pcm[frame * 4 + channel * 2..frame * 4 + channel * 2 + 2]
                .try_into()
                .unwrap(),
        ))
    };
    let mut crossings = Vec::new();
    let mut energy = 0.;
    for i in start + 1..end {
        let before = at(i - 1);
        let now = at(i);
        energy += now * now;
        if before <= 0. && now > 0. {
            crossings.push((i - 1) as f64 - before / (now - before));
        }
    }
    assert!(crossings.len() > 3);
    let hz =
        (crossings.len() - 1) as f64 * RATE as f64 / (crossings.last().unwrap() - crossings[0]);
    (hz, (energy / (end - start - 1) as f64).sqrt())
}
