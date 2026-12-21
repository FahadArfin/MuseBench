#[test]
fn saved_transcript_reopens_in_original_service_without_remote_access() {
    use super::super::closed_work_library::OrdinaryWorkLibrary;
    use musebench_core::work::creative_edit::{CreativeChange,controls::{Action,timeline::Change}};
    let f=Fixture::new();
    let profile=Arc::new(f.create("cold-transcript").unwrap());
    let path=f.root.join("cold-transcript");
    let script=PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../test/fixtures/native-work-cold-timeline.mjs");
    let original=|mode:&str|{
        let out=std::process::Command::new("node").arg(&script).arg(&path).arg(mode).output().unwrap();
        assert!(out.status.success(),"{}",String::from_utf8_lossy(&out.stderr));
        out.stdout
    };
    // Claim the disposable source roots before the original service populates them.
    drop(OrdinaryWorkLibrary::open(profile.clone()).unwrap());
    let oracle:serde_json::Value=serde_json::from_slice(&original("seed")).unwrap();
    let id=oracle["itemId"].as_str().unwrap();
    let open=||{
        let mut library=OrdinaryWorkLibrary::open(profile.clone()).unwrap();
        library.list("",None,None).unwrap();
        let timeline=library.document(id,0,0,0).unwrap().controls.timeline.unwrap();
        let asset=timeline.assets.iter().find(|a|a.wav).unwrap().reference.clone();
        (library,asset)
    };
    {
        let (library,asset)=open();
        library.fixture_transcript_receipt(id,&asset.id,&asset.hash);
    }
    let (mut library,asset)=open();
    let job=library.speech_jobs(id,0,&asset.id,&asset.hash).unwrap().remove(0);
    assert!(job.historical_turns.is_none());
    let exact=job.import.unwrap();
    let expected_turns=exact.turns.clone();
    let change=Action::Timeline(Change::AppendTranscript(exact));
    let receipt=library.fixture_creative(id,0,CreativeChange::Manage(&change)).unwrap();
    assert_eq!(receipt.revision,1);
    assert!(library.fixture_creative(id,0,CreativeChange::Manage(&change)).is_err());
    drop(library);
    original("verify-transcript");
    let mut reopened=OrdinaryWorkLibrary::open(profile).unwrap();
    reopened.list("",None,None).unwrap();
    reopened.document(id,1,0,0).unwrap();
    let historical=reopened.speech_jobs(id,1,&asset.id,&asset.hash).unwrap().remove(0);
    assert_eq!(historical.revision,0);
    assert!(historical.import.is_none(), "historical transcript has no insertion capability");
    assert_eq!(historical.historical_turns.as_deref(),Some(&expected_turns));
}

#[test]
fn cold_video_timeline_edits_reopen_in_original_service(){
    use super::super::closed_work_library::OrdinaryWorkLibrary;
    use musebench_core::work::creative_edit::{CreativeChange,controls::{Action,timeline::{Change,Edit,TrackSetting}}};
    let f=Fixture::new();let profile=Arc::new(f.create("cold-timeline").unwrap());let path=f.root.join("cold-timeline");
    let script=PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../test/fixtures/native-work-cold-timeline.mjs");
    let original=|mode:&str|{let r=std::process::Command::new("node").arg(&script).arg(&path).arg(mode).output().unwrap();assert!(r.status.success(),"{}",String::from_utf8_lossy(&r.stderr));serde_json::from_slice::<serde_json::Value>(&r.stdout).unwrap()};
    let mut library=OrdinaryWorkLibrary::open(profile).unwrap();
    let oracle=original("seed");let id=oracle["itemId"].as_str().unwrap();let original_id=oracle["clip"].as_str().unwrap().to_owned();
    library.list("",None,None).unwrap();
    let view=library.document(id,0,0,0).unwrap().controls.timeline.unwrap();
    let asset=view.assets[1].reference.clone();let mut invalid=asset.clone();invalid.hash="0".repeat(64);
    assert!(library.fixture_creative(id,0,CreativeChange::Manage(&Action::Timeline(Change::Insert{asset:invalid,track:"video-1".into(),at:0}))).is_err());
    let mut revision=0;let mut change=|op|{let action=Action::Timeline(op);let receipt=library.fixture_creative(id,revision,CreativeChange::Manage(&action)).unwrap_or_else(|e|panic!("Revision {revision}: {action:?}: {e:?}"));revision=receipt.revision;library.open_written(&receipt,"Editable sequence","video").unwrap().controls.timeline.unwrap()};
    let clip=|id:&str,edit|Change::Clip{id:id.into(),edit};
    let x=change(Change::AddTitle{track:"titles-1".into(),at:0});let title=x.clips.iter().find(|c|c.kind=="text").unwrap().id.clone();
    change(clip(&title,Edit::Title("Act I\nCafé 🧭".into())));
    change(Change::Insert{asset:asset.clone(),track:"video-1".into(),at:30000});
    change(clip(&original_id,Edit::Trim{start:1000,end:24000,ripple:false}));
    change(clip(&original_id,Edit::Split(12000)));
    let before=change(clip(&original_id,Edit::Move{at:3000,track:"video-1".into()}));
    let after=change(clip(&original_id,Edit::Duplicate));
    let copy=after.clips.iter().find(|c|c.track=="video-1"&&before.clip(&c.id).is_none()).unwrap().id.clone();
    change(clip(&original_id,Edit::Replace(asset)));change(clip(&copy,Edit::Delete{ripple:true}));
    change(clip(&original_id,Edit::Fit(true)));change(clip(&original_id,Edit::Crossfade(3000)));
    let grown=change(clip(&original_id,Edit::Duration(60001)));assert_eq!(grown.clip(&original_id).unwrap().duration,60001);
    let shorter=change(clip(&original_id,Edit::Duration(501)));assert_eq!(shorter.clip(&original_id).unwrap().duration,501);
    change(clip(&title,Edit::Duration(150001)));change(clip(&title,Edit::Duration(1)));
    change(clip("placeholder-original",Edit::Duration(120000)));
    change(clip("source-audio",Edit::Speed{speed:2.0,ripple:false}));
    let trimmed=change(clip("source-audio",Edit::SourceIn{source_ticks:9000.0,ripple:false}));assert_eq!(trimmed.clip("source-audio").unwrap().source_in,9000);
    change(clip("source-audio",Edit::Speed{speed:0.5,ripple:true}));
    let rippled=change(clip("source-audio",Edit::SourceIn{source_ticks:10500.0,ripple:true}));assert_eq!(rippled.clip("source-audio").unwrap().source_in,10500);
    use musebench_core::work::creative_edit::controls::timeline::inspector::{Duck,Setting};
    change(clip(&original_id,Edit::Inspector(Setting::X(-37.5))));
    change(clip(&original_id,Edit::Inspector(Setting::Y(81.25))));
    change(clip("source-audio",Edit::Inspector(Setting::FadeIn(601))));
    change(clip("source-audio",Edit::Inspector(Setting::FadeOut(1703))));
    let mut duck=Duck{track:"video-1".into(),amount:0.3,attack:3000,release:6000};
    change(clip("source-audio",Edit::Inspector(Setting::Duck(Some(duck.clone())))));
    duck.amount=0.15;duck.attack=451;duck.release=7001;
    let metered=change(clip("source-audio",Edit::Inspector(Setting::Duck(Some(duck)))));
    change(clip("source-audio",Edit::Inspector(Setting::Duck(None))));
    change(Change::Track{id:"audio-1".into(),setting:TrackSetting::Locked(true)});
    change(Change::Track{id:"video-1".into(),setting:TrackSetting::Locked(true)});
    assert_eq!(revision,29);
    for (expected_revision,edit) in [(29,clip(&original_id,Edit::Delete{ripple:false})),(29,clip(&original_id,Edit::Duration(90000))),(29,clip(&title,Edit::Duration(0))),(29,clip(&title,Edit::Duration(u32::MAX))),(29,clip(&title,Edit::Duration(1))),(28,clip(&title,Edit::Duration(2)))]{assert!(library.fixture_creative(id,expected_revision,CreativeChange::Manage(&Action::Timeline(edit))).is_err());}
    let saved=library.document(id,29,0,0).unwrap().controls.timeline.unwrap();
    for kind in ["audio","video"]{let mut unsupported=saved.clone();let c=unsupported.clips.iter_mut().find(|c|c.id==title).unwrap();c.kind=kind.into();assert!(!clip(&title,Edit::Duration(500)).permitted(&unsupported,30000));}
    let mut bounded=saved.clone();let c=bounded.clips.iter_mut().find(|c|c.id==title).unwrap();c.source_in=i32::MAX as u32;assert!(!clip(&title,Edit::Duration(500)).permitted(&bounded,30000));
    assert!(library.fixture_creative(id,29,CreativeChange::Manage(&Action::Timeline(clip("source-audio",Edit::SourceIn{source_ticks:12000.0,ripple:false})))).is_err());
    assert!(library.fixture_creative(id,28,CreativeChange::Manage(&Action::Timeline(clip("source-audio",Edit::Speed{speed:1.0,ripple:false})))).is_err());
    let mut unlocked=saved.clone();unlocked.tracks.iter_mut().find(|t|t.id=="audio-1").unwrap().locked=false;
    for source_ticks in [f64::NAN,f64::INFINITY,-1.0,10500.0,10499.0,39000.0,f64::from(u32::MAX)]{assert!(!clip("source-audio",Edit::SourceIn{source_ticks,ripple:false}).permitted(&unlocked,30000));}
    for speed in [f64::NAN,0.24,4.01,0.5]{assert!(!clip("source-audio",Edit::Speed{speed,ripple:false}).permitted(&unlocked,30000));}
    assert!(!clip(&title,Edit::SourceIn{source_ticks:500.0,ripple:false}).permitted(&unlocked,30000));
    drop(library);
    let verified=original("verify");assert_eq!(verified["snapshots"].as_array().unwrap().len(),29);
    let points=verified["envelopes"].as_array().unwrap();assert_eq!(points.len(),7);
    for point in points{
        let tick=point[0].as_u64().unwrap() as u32;
        let gain=metered.gain_at(metered.clip("source-audio").unwrap(),tick).unwrap();
        assert!((gain-point[1].as_f64().unwrap()).abs()<1e-10,"Envelope at tick {tick}");
    }
}

#[test]
fn cold_video_storyboard_edits_reopen_in_original_service() {
    use super::super::closed_work_library::OrdinaryWorkLibrary;
    use musebench_core::work::creative_edit::{CreativeChange,controls::{Action,storyboard::{Change,Edit,Transition}}};
    let f=Fixture::new();let profile=Arc::new(f.create("cold-timeline").unwrap());let path=f.root.join("cold-timeline");
    let script=PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../test/fixtures/native-work-cold-timeline.mjs");
    let original=|mode:&str|{let r=std::process::Command::new("node").arg(&script).arg(&path).arg(mode).output().unwrap();assert!(r.status.success(),"{}",String::from_utf8_lossy(&r.stderr));serde_json::from_slice::<serde_json::Value>(&r.stdout).unwrap()};
    let mut library=OrdinaryWorkLibrary::open(profile).unwrap();let seeded=original("seed-storyboard");let id=seeded["itemId"].as_str().unwrap();
    library.list("",None,None).unwrap();
    let first=library.document(id,0,0,0).unwrap().controls.storyboard.unwrap();
    assert_eq!(first.count,12);assert_eq!(first.scenes.len(),10);assert!(first.more);assert_eq!(first.assets.len(),3);
    assert_eq!(first.asset_page(0).len(),3);assert!(first.asset_page(usize::MAX).is_empty());assert_eq!(first.asset_page_count(),1);
    assert!(library.fixture_creative(id,0,CreativeChange::Manage(&Action::Storyboard(Change::BuildTimeline{confirmed:false}))).is_err());
    assert!(library.fixture_creative(id,0,CreativeChange::Manage(&Action::Storyboard(Change::Scene{id:"saved-scene-11".into(),edit:Edit::Remove}))).is_err());
    let image=first.assets[0].reference.clone();let video=first.assets[2].reference.clone();
    let saved=library.fixture_creative(id,0,CreativeChange::Manage(&Action::Storyboard(Change::Add))).unwrap();
    library.open_written(&saved,"Editable sequence","video").unwrap();
    let page=library.document(id,1,0,1).unwrap().controls.storyboard.unwrap();assert_eq!(page.scenes.len(),3);assert!(!page.more);
    let added=page.scenes.last().unwrap().id.clone();assert_eq!(page.scenes.last().unwrap().index,12);
    let mut wrong=image.clone();wrong.hash="0".repeat(64);
    for edit in [Edit::Media(Some(wrong)),Edit::Duration(0),Edit::Duration(u32::MAX),Edit::Title("x".repeat(1001)),Edit::Narration("x".repeat(10001)),Edit::Move(13)] {
        assert!(library.fixture_creative(id,1,CreativeChange::Manage(&Action::Storyboard(Change::Scene{id:added.clone(),edit}))).is_err());
    }
    let edits=[Edit::Title("Café 🧭".into()),Edit::Duration(90001),Edit::Narration("Narration\n日本語".into()),Edit::Caption("Caption\n界".into()),Edit::Transition(Transition::Crossfade),Edit::Media(Some(image.clone())),Edit::Media(Some(video)),Edit::Media(None),Edit::Move(0),Edit::Media(Some(image))];
    let mut revision=1;
    for edit in edits {
        library.document(id,revision,0,if revision<10 {1}else{0}).unwrap();
        let action=Action::Storyboard(Change::Scene{id:added.clone(),edit});
        assert!(library.fixture_creative(id,revision-1,CreativeChange::Manage(&action)).is_err());
        let saved=library.fixture_creative(id,revision,CreativeChange::Manage(&action)).unwrap();revision=saved.revision;
        library.open_written(&saved,"Editable sequence","video").unwrap();
    }
    assert_eq!(revision,11);library.document(id,11,0,1).unwrap();
    let saved=library.fixture_creative(id,11,CreativeChange::Manage(&Action::Storyboard(Change::Scene{id:"saved-scene-11".into(),edit:Edit::Remove}))).unwrap();
    let page=library.open_written(&saved,"Editable sequence","video").unwrap().controls.storyboard.unwrap();
    assert_eq!(page.count,12);assert_eq!(page.replaced_tracks,4);assert_eq!(page.replaced_clips,6);
    let duration=page.duration_ticks;let missing=page.missing_media.len();
    let saved=library.fixture_creative(id,12,CreativeChange::Manage(&Action::Storyboard(Change::BuildTimeline{confirmed:true}))).unwrap();
    let final_page=library.open_written(&saved,"Editable sequence","video").unwrap();assert_eq!(saved.revision,13);
    assert_eq!(final_page.controls.timeline.unwrap().tracks.len(),3);
    drop(library);let result=original("verify-storyboard");assert_eq!(result["revisions"],13);assert_eq!(result["duration"],duration);assert_eq!(result["missing"],missing);
}
