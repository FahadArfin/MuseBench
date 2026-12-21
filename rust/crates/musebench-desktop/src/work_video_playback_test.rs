use super::video::playback::Prepared;
use musebench_platform::{
    ordinary_admission::{OrdinaryLaunchIntent, UnverifiedOwnerClaim},
    ordinary_profile::{OrdinaryProfile, OrdinaryWorkLibrary, WorkSaveError},
    process::OrdinaryWorker,
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
#[test]
fn retained_video_frames_match_one_shot_with_revision_seek_and_cancel_fences() {
    fn send_sync<T: Send + Sync>() {}
    send_sync::<super::video::playback::Playback>();
    let target = fs::canonicalize(std::env::var_os("CARGO_TARGET_DIR").unwrap()).unwrap();
    let text = target.to_str().unwrap();
    let target = Path::new(text.strip_prefix(r"\\?\").unwrap_or(text));
    let mut nonce = [0; 16];
    getrandom::fill(&mut nonce).unwrap();
    let root = target.join(format!(
        "work-playback-{}",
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
            generation: Some("sequential-video"),
            capability: Some(&"a".repeat(64)),
        },
    )
    .unwrap();
    let profile =
        Arc::new(OrdinaryProfile::create(intent.profile_request(), intent.scope()).unwrap());
    OrdinaryWorker::initialize_new_workspace(profile.clone()).unwrap();
    let original = |mode| {
        let output = Command::new("node")
            .arg(
                PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("../../../test/fixtures/native-work-playback.mjs"),
            )
            .arg(&path)
            .arg(mode)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap()
    };
    let oracle = original("seed");
    let id = oracle["itemId"].as_str().unwrap();
    let mut library = OrdinaryWorkLibrary::open(profile).unwrap();
    library.list("", None, None).unwrap();
    library.document(id, 0, 0, 0).unwrap();
    let ticks = [0, 6000, 12000, 18000, 24000, 29999];
    let mut expected = Vec::new();
    let prepared = library
        .prepare_video_playback(
            id,
            0,
            0,
            || true,
            |saved, a, b| {
                assert_eq!(saved.assets.len(), 2);
                assert_eq!(b, 30000);
                for tick in ticks {
                    expected.push(super::video::preview(saved, tick, &|| true).unwrap());
                }
                Prepared::from_saved(saved, a, b, &|| true)
                    .map_err(|_| WorkSaveError::Compatibility)
            },
        )
        .unwrap();
    assert!(prepared.matches(id, 0));
    assert!(!prepared.matches(id, 1));
    assert!(library
        .prepare_video_playback(
            id,
            1,
            0,
            || true,
            |_, _, _| -> Result<(), WorkSaveError> { panic!("Stale revision prepared") }
        )
        .is_err());
    assert!(library
        .prepare_video_playback(
            id,
            0,
            0,
            || false,
            |_, _, _| -> Result<(), WorkSaveError> { panic!("Cancelled source prepared") }
        )
        .is_err());
    // Exercise the actual timeline cache and worker together. A cache hit can
    // jump ahead or backwards without moving the sequential decoder. Only a
    // successfully rendered uncached frame advances the decoder position.
    let cache_input = library
        .prepare_video_playback(
            id, 0, 0, || true,
            |s, _, _| Prepared::from_saved(s, 0, 6001, &|| true)
                .map_err(|_| WorkSaveError::Compatibility),
        )
        .unwrap();
    let cache = Arc::new(cache_input.timeline_cache(Arc::new(AtomicBool::new(true))).unwrap());
    let mixed = library
        .prepare_video_playback(
            id, 0, 0, || true,
            |s, a, b| Prepared::from_saved(s, a, b, &|| true)
                .map_err(|_| WorkSaveError::Compatibility),
        )
        .unwrap()
        .using_proxy(Some(Arc::downgrade(&cache)));
    let mut mixed = mixed.start(Arc::new(AtomicBool::new(true))).unwrap();
    assert_eq!(mixed.frame(6000).unwrap(), expected[1]);
    assert_eq!(mixed.decoder_opens(), 0, "Cached frame opened the decoder");
    cache.set_enabled(false);
    assert_eq!(mixed.frame(12000).unwrap(), expected[2]);
    assert_eq!(mixed.decoder_opens(), 1);
    cache.set_enabled(true);
    assert_eq!(mixed.frame(0).unwrap(), expected[0]);
    assert_eq!(mixed.decoder_opens(), 1);
    cache.set_enabled(false);
    assert!(mixed.frame(6000).is_err(), "Uncached backward seek needs a new session");
    mixed.stop().ok();
    // Clip proxies supply only the selected source picture. Turning the
    // proxy off must resume the original decoder at the requested tick.
    let clip_source = library.prepare_video_playback(
        id, 0, 0, || true,
        |s, _, _| {
            let clip = s.document["data"]["tracks"][0]["clips"][0]["id"]
                .as_str().ok_or(WorkSaveError::Compatibility)?;
            super::video::playback::ProxySource::capture(s, clip, 0, 6001)
                .map_err(|_| WorkSaveError::Compatibility)
        },
    ).unwrap();
    let clip_cache = Arc::new(clip_source.prepare(Arc::new(AtomicBool::new(true))).unwrap());
    let clip_input = library.prepare_video_playback(
        id, 0, 0, || true,
        |s, a, b| Prepared::from_saved(s, a, b, &|| true)
            .map_err(|_| WorkSaveError::Compatibility),
    ).unwrap().using_proxy(Some(Arc::downgrade(&clip_cache)));
    let mut clip_session = clip_input.start(Arc::new(AtomicBool::new(true))).unwrap();
    assert!(!clip_session.frame(0).unwrap().is_empty());
    assert_eq!(clip_session.decoder_opens(), 0);
    clip_cache.set_enabled(false);
    assert_eq!(clip_session.frame(6000).unwrap(), expected[1]);
    assert_eq!(clip_session.decoder_opens(), 1);
    clip_session.stop().unwrap();
    let active = Arc::new(AtomicBool::new(true));
    let mut session = prepared.start(active.clone()).unwrap();
    assert!(session.matches(id, 0));
    for (i, tick) in ticks.iter().enumerate() {
        let frame = session.frame(*tick).unwrap();
        assert_eq!(
            frame, expected[i],
            "Frame {tick} differs from one-shot compositor"
        );
        assert_eq!(session.decoder_opens(), 1);
        fs::write(root.join(format!("frame-{tick}.png")), frame).unwrap();
    }
    assert_ne!(expected[0], expected[2]);
    assert!(session.frame(6000).is_err());
    let _ = session.stop();
    let seek = library
        .prepare_video_playback(
            id,
            0,
            6000,
            || true,
            |s, a, b| {
                Prepared::from_saved(s, a, b, &|| true).map_err(|_| WorkSaveError::Compatibility)
            },
        )
        .unwrap();
    let mut seek = seek.start(active.clone()).unwrap();
    assert_eq!(seek.frame(6000).unwrap(), expected[1]);
    assert_eq!(seek.decoder_opens(), 1);
    active.store(false, Ordering::Release);
    assert!(seek.frame(12000).is_err());
    seek.stop().unwrap();
    let stopped = Arc::new(AtomicBool::new(false));
    let p = library
        .prepare_video_playback(
            id,
            0,
            0,
            || true,
            |s, a, b| {
                Prepared::from_saved(s, a, b, &|| true).map_err(|_| WorkSaveError::Compatibility)
            },
        )
        .unwrap();
    assert!(p.start(stopped).is_err());
    let p = library
        .prepare_video_playback(
            id,
            0,
            0,
            || true,
            |s, a, b| {
                Prepared::from_saved(s, a, b, &|| true).map_err(|_| WorkSaveError::Compatibility)
            },
        )
        .unwrap();
    let p = p.start(Arc::new(AtomicBool::new(true))).unwrap();
    let before = Instant::now();
    drop(p);
    assert!(before.elapsed() < Duration::from_millis(100));
    // Exercise replacement and shutdown after a real decoder has opened. The
    // stalled case injects a cancellable wait at the read boundary; native
    // asynchronous callback cancellation is covered separately.
    for stalled in [false, true] {
        let (entered, entry) = std::sync::mpsc::sync_channel(1);
        let (released, cleanup) = std::sync::mpsc::sync_channel(1);
        let prepared = library.prepare_video_playback(
            id, 0, 0, || true,
            |s, a, b| Prepared::from_saved(s, a, b, &|| true)
                .map_err(|_| WorkSaveError::Compatibility),
        ).unwrap().with_lifecycle_probe(super::video::playback::LifecycleProbe {
            stall_at: stalled.then_some(6000), entered, released,
        });
        let active = Arc::new(AtomicBool::new(true));
        let mut playback = prepared.start(active.clone()).unwrap();
        playback.frame(0).unwrap();
        assert_eq!(playback.decoder_opens(), 1);
        if stalled {
            playback.queue_probe_frame(6000);
            entry.recv_timeout(Duration::from_secs(5)).unwrap();
            active.store(false, Ordering::Release);
        }
        drop(playback);
        cleanup.recv_timeout(Duration::from_secs(10)).unwrap();
    }
    drop(library);
    let readback = original("verify");
    fs::write(root.join("playback-proof.json"),serde_json::to_vec_pretty(&serde_json::json!({"ticks":ticks,"matchingOneShotFrames":6,"decoderOpens":1,"seekNewSession":true,"staleRevisionRejected":true,"cancelConfirmed":true,"dropNonblocking":true,"readback":readback,"sourceMovieSha256":oracle["sourceMovieSha256"],"outputDeviceOpened":false})).unwrap()).unwrap();
    println!("Sequential video proof: {}", root.display());
}
