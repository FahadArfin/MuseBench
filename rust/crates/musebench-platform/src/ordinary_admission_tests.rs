use super::*;
const CAPABILITY: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
fn owner() -> UnverifiedOwnerClaim<'static> {
    UnverifiedOwnerClaim {
        generation: Some("generation-a1"),
        capability: Some(CAPABILITY),
    }
}
fn args() -> Vec<String> {
    vec![
        "--ordinary-code".into(),
        "--new-native-data-dir".into(),
        r"C:\owned-tests\new-native-data".into(),
    ]
}
#[test]
fn explicit_request_retains_only_fixed_scope_worker_and_new_profile_intent() {
    let request = OrdinaryLaunchIntent::parse(&args(), owner());
    assert!(
        request.is_ok(),
        "a well-formed explicit request must be representable without owning/opening it"
    );
    let request = request.unwrap();
    assert_eq!(request.scope(), RuntimeOwnerScope::OrdinaryCodeCliOwned);
    assert_ne!(request.scope(), RuntimeOwnerScope::DisposableFixture);
    assert_eq!(request.worker(), FixedOrdinaryWorker::CodeExecCliOwnedV1);
    assert_eq!(
        request.worker().relative_path(),
        "src/compat/native-ordinary-code-worker.mjs"
    );
    assert_eq!(
        request.profile_request().path(),
        std::path::Path::new(r"C:\owned-tests\new-native-data")
    );
    assert_eq!(request.owner_generation(), "generation-a1");
}
#[test]
fn explicit_flags_can_reorder_without_opening_or_discovering_anything() {
    let reordered = vec![
        "--new-native-data-dir".into(),
        r"D:\owned-tests\new-native-data".into(),
        "--ordinary-code".into(),
    ];
    assert!(OrdinaryLaunchIntent::parse(&reordered, owner()).is_ok());
}
#[test]
fn absent_partial_duplicate_and_missing_values_are_rejected() {
    for values in [
        vec![],
        vec!["--ordinary-code".into()],
        vec!["--new-native-data-dir".into(), r"C:\new".into()],
        vec!["--ordinary-code".into(), "--new-native-data-dir".into()],
        vec![
            "--ordinary-code".into(),
            "--ordinary-code".into(),
            "--new-native-data-dir".into(),
            r"C:\new".into(),
        ],
        vec![
            "--ordinary-code".into(),
            "--new-native-data-dir".into(),
            r"C:\new".into(),
            "--new-native-data-dir".into(),
            r"C:\other".into(),
        ],
    ] {
        assert!(OrdinaryLaunchIntent::parse(&values, owner()).is_err());
    }
}
#[test]
fn any_fixture_readback_benchmark_control_or_unknown_flag_is_rejected() {
    for flag in [
        "--fixture-root",
        "--data-dir",
        "--code-readback",
        "--native-work-golden",
        "--benchmark-plan",
        "--continuation-fixture",
        "--continuation-runtime-fixture",
        "--continuation-personal-fixture",
        "--native-control",
        "--validate-package",
        "--browser-probe",
        "--unknown-ordinary-option",
    ] {
        let mut values = args();
        values.push(flag.into());
        values.push("synthetic".into());
        assert!(
            OrdinaryLaunchIntent::parse(&values, owner()).is_err(),
            "{flag}"
        );
        let mut balanced = args();
        balanced[1] = flag.into();
        assert!(
            OrdinaryLaunchIntent::parse(&balanced, owner()).is_err(),
            "balanced {flag}"
        );
    }
}
#[test]
fn worker_environment_argv_and_owner_secret_are_not_command_line_inputs() {
    for flag in [
        "--worker",
        "--host-script",
        "--node-exe",
        "--helper-exe",
        "--env",
        "--argv",
        "--ordinary-owner-generation",
        "--ordinary-owner-capability",
        "--",
        "--ordinary-code=exec",
    ] {
        let mut values = args();
        values.push(flag.into());
        values.push("untrusted".into());
        assert!(
            OrdinaryLaunchIntent::parse(&values, owner()).is_err(),
            "{flag}"
        );
        let mut balanced = args();
        balanced[1] = flag.into();
        assert!(
            OrdinaryLaunchIntent::parse(&balanced, owner()).is_err(),
            "balanced {flag}"
        );
    }
}
#[test]
fn missing_or_malformed_unverified_owner_claims_are_rejected() {
    for generation in [
        None,
        Some(""),
        Some("bad generation"),
        Some("../generation"),
        Some("generation\n"),
        Some("gen:cap"),
    ] {
        assert!(OrdinaryLaunchIntent::parse(
            &args(),
            UnverifiedOwnerClaim {
                generation,
                capability: Some(CAPABILITY)
            }
        )
        .is_err());
    }
    for capability in [
        None,
        Some(""),
        Some("aaaa"),
        Some("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"),
        Some("gggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggg"),
    ] {
        assert!(OrdinaryLaunchIntent::parse(
            &args(),
            UnverifiedOwnerClaim {
                generation: Some("generation-a1"),
                capability
            }
        )
        .is_err());
    }
}
#[test]
fn overlong_unverified_generation_is_rejected() {
    let long = "g".repeat(129);
    assert!(OrdinaryLaunchIntent::parse(
        &args(),
        UnverifiedOwnerClaim {
            generation: Some(&long),
            capability: Some(CAPABILITY)
        }
    )
    .is_err());
}
#[test]
fn relative_unc_device_environment_and_ambiguous_paths_are_rejected() {
    for path in [
        "",
        r"relative\new",
        r"C:new",
        r"\new",
        r"\\server\share\new",
        r"\\?\C:\new",
        r"\\.\C:\new",
        r"%APPDATA%\MuseBench",
        r"C:\",
        r"C:\new\..\existing",
        r"C:\new\.\child",
        r"C:\new\\child",
        r"C:\new\child ",
        r"C:\new\child.",
        r"C:\new\data:stream",
        r"C:/new/data",
        r"C:\new\*.data",
    ] {
        let mut values = args();
        values[2] = path.into();
        assert!(
            OrdinaryLaunchIntent::parse(&values, owner()).is_err(),
            "{path}"
        );
    }
}
#[test]
fn malformed_or_oversized_argument_frames_are_rejected() {
    let mut values = args();
    values[2] = "C:\\new\\bad\0name".into();
    assert!(OrdinaryLaunchIntent::parse(&values, owner()).is_err());
    let mut values = args();
    values[2] = format!("C:\\new\\{}", "x".repeat(32760));
    assert!(OrdinaryLaunchIntent::parse(&values, owner()).is_err());
    let mut values = args();
    values.extend(std::iter::repeat_n("--ordinary-code".into(), 1000));
    assert!(OrdinaryLaunchIntent::parse(&values, owner()).is_err());
}
#[test]
fn debug_output_cannot_disclose_capability_or_selected_profile() {
    let request = OrdinaryLaunchIntent::parse(&args(), owner());
    assert!(
        request.is_ok(),
        "representable request required for redaction check"
    );
    let debug = format!("{:?}", request.unwrap());
    assert!(!debug.contains(CAPABILITY));
    assert!(!debug.contains("owned-tests"));
    assert!(!debug.contains("generation-a1"));
    assert!(debug.contains("unverified"));
}

fn with_path(path: String) -> Vec<String> {
    let mut values = args();
    values[2] = path;
    values
}

#[test]
fn reserved_dos_names_are_rejected_case_insensitively_with_extensions_in_every_component() {
    let mut names = vec!["CON".to_owned(), "PRN".into(), "AUX".into(), "NUL".into()];
    for prefix in ["COM", "LPT"] {
        for digit in 1..=9 {
            names.push(format!("{prefix}{digit}"));
        }
    }
    for name in names {
        for case in [name.clone(), name.to_ascii_lowercase()] {
            for suffix in ["", ".txt", ".tar.gz"] {
                for path in [
                    format!(r"C:\{case}{suffix}"),
                    format!(r"C:\new\{case}{suffix}"),
                    format!(r"C:\new\{case}{suffix}\child"),
                ] {
                    assert!(
                        OrdinaryLaunchIntent::parse(&with_path(path.clone()), owner()).is_err(),
                        "{path}"
                    );
                }
            }
        }
    }
}

#[test]
fn windows_superscript_one_two_three_port_names_are_also_reserved() {
    for prefix in ["COM", "com", "LPT", "lPt"] {
        for digit in ['\u{00b9}', '\u{00b2}', '\u{00b3}'] {
            for suffix in ["", ".txt", ".tar.gz"] {
                for path in [
                    format!(r"C:\{prefix}{digit}{suffix}"),
                    format!(r"C:\new\{prefix}{digit}{suffix}\child"),
                ] {
                    assert!(
                        OrdinaryLaunchIntent::parse(&with_path(path.clone()), owner()).is_err(),
                        "{path}"
                    );
                }
            }
        }
    }
}

#[test]
fn reserved_names_with_trailing_dot_space_or_stream_forms_remain_rejected() {
    for component in [
        "NUL.",
        "nul ",
        "Con.txt.",
        "pRn.tar.gz ",
        "COM9.",
        "LPT1 ",
        "COM\u{00b9}.txt ",
        "LPT\u{00b3}.",
        "NUL:stream",
    ] {
        let path = format!(r"C:\new\{component}");
        assert!(
            OrdinaryLaunchIntent::parse(&with_path(path.clone()), owner()).is_err(),
            "{path}"
        );
    }
}

#[test]
fn nonreserved_lookalikes_and_leading_dot_names_still_represent_intent() {
    for component in [
        "COM0",
        "COM10",
        "LPT0",
        "LPT10",
        "CONSOLE",
        "conifer.txt",
        "AUXILIARY",
        "PRINTER",
        "NULLED",
        "file.CON",
        ".CON",
        "COM\u{2074}",
        "LPT\u{2074}",
    ] {
        let path = format!(r"C:\new\{component}");
        assert!(
            OrdinaryLaunchIntent::parse(&with_path(path.clone()), owner()).is_ok(),
            "{path}"
        );
    }
}

#[test]
fn existing_profile_requires_an_explicit_distinct_intent() {
    let mut values=args();values[1]="--existing-native-data-dir".into();
    let intent=OrdinaryLaunchIntent::parse(&values,owner()).unwrap();
    assert_eq!(intent.profile_request().mode(),OrdinaryProfileMode::Existing);
    let new=OrdinaryLaunchIntent::parse(&args(),owner()).unwrap();
    assert_eq!(new.profile_request().mode(),OrdinaryProfileMode::New);
    values.push("--new-native-data-dir".into());values.push(r"C:\other".into());
    assert!(OrdinaryLaunchIntent::parse(&values,owner()).is_err());
}
