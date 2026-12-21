#[test]
fn cold_motion_keyframes_presets_and_settings_match_original_history() {
    use super::super::closed_work_library::OrdinaryWorkLibrary;
    use musebench_core::work::creative_edit::{
        controls::{
            animation::{Change, Entry},
            Action,
        },
        CreativeChange,
    };
    let f = Fixture::new();
    let root = f.root.join("cold-animation");
    let mut owner =
        OrdinaryWorkLibrary::open(Arc::new(f.create("cold-animation").unwrap())).unwrap();
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../test/fixtures/native-work-animation.mjs");
    let original = |mode: &str| {
        let o = std::process::Command::new("node")
            .arg(&script)
            .arg(&root)
            .arg(mode)
            .output()
            .unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        serde_json::from_slice::<serde_json::Value>(&o.stdout).unwrap()
    };
    let seed = original("seed");
    let id = seed["id"].as_str().unwrap();
    owner.list("", None, None).unwrap();
    let initial = owner
        .document(id, 0, 0, 0)
        .unwrap()
        .controls
        .animation
        .unwrap();
    assert!(!initial
        .rows
        .iter()
        .any(|r| matches!(r,Entry::Node(n) if n.id=="locked")));
    let mut r = 0;
    let node=initial.rows.iter().find_map(|entry| match entry {
        Entry::Node(node) if node.id=="rect"=>Some(node),
        _=>None
    }).unwrap();
    for (property,expected) in seed["at550"].as_object().unwrap(){
        assert_eq!(node.editor_value(property,550),expected.as_f64());
    }
    let mut apply = |change| {
        let action = Action::Animation(change);
        let receipt = owner
            .fixture_creative(id, r, CreativeChange::Manage(&action))
            .unwrap_or_else(|e| panic!("Animation edit {r}: {action:?}: {e:?}"));
        r = receipt.revision;
        owner
            .open_written(&receipt, "Saved animation", "motion")
            .unwrap()
            .controls
            .animation
            .unwrap()
    };
    let set = |v, e: &str| Change::Set {
        scene: "opening".into(),
        node: "rect".into(),
        tick: 250,
        value: v,
        property: "x".into(),
        easing: e.into(),
    };
    apply(Change::Rate(24));
    apply(Change::Loop(true));
    apply(Change::Duration {
        scene: "opening".into(),
        ticks: 2000,
    });
    let find = |p: musebench_core::work::creative_edit::controls::animation::Page| {
        p.rows
            .into_iter()
            .find_map(|r| match r {
                Entry::Key(k) if k.property == "x" && k.tick == 250 => Some(k),
                _ => None,
            })
            .unwrap()
    };
    let key = find(apply(set(42., "ease-in")));
    assert_eq!(key.id, find(apply(set(64., "ease-in-out"))).id);
    apply(Change::Move {
        scene: "opening".into(),
        track: key.track.clone(),
        key: key.id.clone(),
        tick: 750,
    });
    apply(Change::Preset {
        scene: "opening".into(),
        node: "rect".into(),
        preset: "fade".into(),
    });
    apply(Change::Delete {
        scene: "opening".into(),
        track: key.track,
        key: key.id,
    });
    assert_eq!(r, 8);
    let update = |value, easing: &str| Change::Update {
        scene: "opening".into(),
        track: "paged-y-track".into(),
        key: "y-key-9".into(),
        value,
        easing: easing.into(),
    };
    let first = owner
        .document(id, 8, 0, 0)
        .unwrap()
        .controls
        .animation
        .unwrap();
    assert!(!update(123.5, "step").permitted(&first));
    let paged = owner
        .document(id, 8, 0, 1)
        .unwrap()
        .controls
        .animation
        .unwrap();
    assert!(!paged.rows.iter().any(|e| matches!(e, Entry::Node(_))));
    assert!(update(123.5, "step").permitted(&paged));
    for bad in [
        update(f64::NAN, "linear"),
        update(f64::INFINITY, "linear"),
        update(100001., "linear"),
        update(12., "unknown"),
        Change::Update {
            scene: "opening".into(),
            track: "locked-track".into(),
            key: "locked-key".into(),
            value: 30.,
            easing: "linear".into(),
        },
        Change::Update {
            scene: "opening".into(),
            track: "hidden-track".into(),
            key: "hidden-key".into(),
            value: 30.,
            easing: "linear".into(),
        },
    ] {
        assert!(!bad.permitted(&paged));
        assert!(owner
            .fixture_creative(id, 8, CreativeChange::Manage(&Action::Animation(bad)))
            .is_err());
    }
    for (prior, easing) in [(8, "step"), (9, "ease-out")] {
        let action = Action::Animation(update(123.5, easing));
        let receipt = owner
            .fixture_creative(id, prior, CreativeChange::Manage(&action))
            .unwrap();
        owner
            .open_written(&receipt, "Saved animation", "motion")
            .unwrap();
        owner.document(id, prior + 1, 0, 0).unwrap();
        let after = owner
            .document(id, prior + 1, 0, 1)
            .unwrap()
            .controls
            .animation
            .unwrap();
        assert!(after.rows.iter().any(|r| matches!(r,Entry::Key(k) if k.id=="y-key-9" && k.track=="paged-y-track" && k.tick==900 && k.value==123.5 && k.easing==easing)));
    }
    assert!(owner
        .fixture_creative(
            id,
            9,
            CreativeChange::Manage(&Action::Animation(update(50., "linear")))
        )
        .is_err());
    assert!(owner
        .fixture_creative(
            id,
            10,
            CreativeChange::Manage(&Action::Animation(update(123.5, "ease-out")))
        )
        .is_err());
    owner.document(id, 10, 0, 0).unwrap();
    let mut revision = 10;
    let mut save = |change| {
        let receipt = owner
            .fixture_creative(
                id,
                revision,
                CreativeChange::Manage(&Action::Animation(change)),
            )
            .unwrap();
        revision = receipt.revision;
        owner
            .open_written(&receipt, "Saved animation", "motion")
            .unwrap()
            .controls
            .animation
            .unwrap()
    };
    let before = initial
        .rows
        .iter()
        .filter_map(|r| {
            if let Entry::Node(n) = r {
                Some(n.id.clone())
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    let shape = save(Change::Add {
        scene: "opening".into(),
        chart: false,
    });
    let shape_id = shape
        .rows
        .iter()
        .find_map(|r| match r {
            Entry::Node(n) if !before.contains(&n.id) => Some(n.id.clone()),
            _ => None,
        })
        .unwrap();
    let chart = save(Change::Add {
        scene: "opening".into(),
        chart: true,
    });
    let chart_id = chart
        .rows
        .iter()
        .find_map(|r| match r {
            Entry::Node(n) if n.chart.is_some() && n.id != "existing-chart" => Some(n.id.clone()),
            _ => None,
        })
        .unwrap();
    assert_ne!(shape_id, chart_id);
    save(Change::Set {
        scene: "opening".into(),
        node: chart_id.clone(),
        property: "x".into(),
        tick: 0,
        value: 120.,
        easing: "ease-in".into(),
    });
    let edit_chart = |node: &str, labels: &str, values: &str| Change::Chart {
        scene: "opening".into(),
        node: node.into(),
        labels: labels.into(),
        values: values.into(),
    };
    save(edit_chart(
        "existing-chart",
        "A,original,B,C",
        " 0x10 , -2.5e1 ,\t",
    ));
    let final_page = save(edit_chart(&chart_id, " Café 🧭 ,,第二\t", "0b11,0o10,+.5"));
    assert_eq!(revision, 15);
    for (labels, values) in [
        ("A,B", "1"),
        ("A", "Infinity"),
        ("A", "1e101"),
        ("A", "invalid"),
        ("A,B", "NaN,2"),
    ] {
        let bad = edit_chart(&chart_id, labels, values);
        assert!(!bad.permitted(&final_page));
        assert!(owner
            .fixture_creative(id, 15, CreativeChange::Manage(&Action::Animation(bad)))
            .is_err());
    }
    assert!(!edit_chart(&chart_id, &"a,".repeat(1000), &"1,".repeat(1000)).permitted(&final_page));
    assert!(!edit_chart(&chart_id, &"🧭".repeat(501), "1").permitted(&final_page));
    assert!(!edit_chart(&shape_id, "A", "1").permitted(&final_page));
    assert!(owner
        .fixture_creative(
            id,
            14,
            CreativeChange::Manage(&Action::Animation(edit_chart(&chart_id, "changed", "1")))
        )
        .is_err());
    assert!(owner
        .fixture_creative(
            id,
            15,
            CreativeChange::Manage(&Action::Animation(edit_chart(
                &chart_id,
                " Café 🧭 ,,第二\t",
                "3,8,0.5"
            )))
        )
        .is_err());
    drop(owner);
    println!("Original Motion reopened: {}", original("verify"));
}
