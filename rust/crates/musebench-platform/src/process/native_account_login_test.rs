use super::*;

#[test]
fn saved_chat_cli_settings_login_is_separate_from_chat_permissions() {
    let cwd = Path::new(r"C:\isolated");
    let login = Probe::SettingsLogin(SettingsLogin(()));
    assert_eq!(login.arguments(cwd).unwrap(), "login");
    assert!(login.saved_chat_arguments(cwd).is_err());
    assert!(Probe::Login.saved_chat_arguments(cwd).is_err());
    assert!(!login.allowed_for_saved_chat());
}

#[test]
fn native_account_login_projects_only_complete_allowlisted_link_and_device_code() {
    let valid=projection(b"private transcript\n\x1b[32mhttps://auth.meta.com/device?entry=fixture\x1b[0m\nUser code ABCD-1234\n",false);
    assert_eq!(
        valid.login_url.as_deref(),
        Some("https://auth.meta.com/device?entry=fixture")
    );
    assert_eq!(valid.user_code.as_deref(), Some("ABCD-1234"));
    assert!(!format!("{valid:?}").contains("ABCD"));
    for value in [
        "https://auth.meta.com.evil.invalid/device\n",
        "https://user@auth.meta.com/device\n",
        "https://auth.meta.com:8888/device\n",
        "http://auth.meta.com/device\n",
        "https://auth.meta.com\\@evil.invalid/device\n",
    ] {
        assert!(projection(value.as_bytes(), false).login_url.is_none());
    }
    assert!(projection(b"https://auth.meta.com/de", false)
        .login_url
        .is_none());
    assert!(projection(b"code: ABCD-1234Z\n", false).user_code.is_none());
    assert_eq!(
        projection(b"Enter the code ABCD-1234", true)
            .user_code
            .as_deref(),
        Some("ABCD-1234")
    );
}

#[test]
fn native_account_login_owned_peer_finishes_cancels_and_never_publishes_raw_output() {
    let node = std::process::Command::new("node")
        .args(["-p", "process.execPath"])
        .output()
        .unwrap();
    assert!(node.status.success());
    let app = std::path::PathBuf::from(std::str::from_utf8(&node.stdout).unwrap().trim());
    let image = File::open(&app).unwrap();
    let base = std::env::var_os("CARGO_TARGET_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let mut nonce = [0u8; 8];
    getrandom::fill(&mut nonce).unwrap();
    let tmp = base.join(format!(
        "native-login-{}-{}",
        std::process::id(),
        nonce.iter().map(|b| format!("{b:02x}")).collect::<String>()
    ));
    std::fs::create_dir(&tmp).unwrap();
    std::fs::write(tmp.join("package.json"), r#"{"type":"commonjs"}"#).unwrap();
    let env = CliEnvironment::for_fixture(&tmp);
    // A raw file without a held, signed 1.5.5 release must fail pre-launch.
    let raw = run_probe(
        &image, &app, &env, env.home(), Instant::now() + Duration::from_secs(3),
        || true, Probe::SettingsLogin(SettingsLogin(())), |_| -> Result<(), ProcessError> { panic!("unverified login launch") }
    );
    assert!(matches!(raw, Err(ProcessError::Rejected)));
    let script = r#"const assert=require('node:assert/strict');assert.deepEqual(process.argv.slice(2),[]);assert.equal(process.env.META_API_KEY,undefined);assert.equal(process.env.OPENAI_API_KEY,undefined);assert.equal(process.env.HOME,process.env.USERPROFILE);
console.log('do not disclose private raw output');process.stdout.write('https://auth.meta.com/de');
setTimeout(()=>{console.log('vice?entry=fixture');console.log('User code ABCD-1234');if('MODE'==='hang')setInterval(()=>{},1000);else if('MODE'==='error')process.exitCode=7;},30);"#;
    for mode in ["success", "error", "cancel"] {
        std::fs::write(
            tmp.join("login"),
            script.replace("MODE", if mode == "cancel" { "hang" } else { mode }),
        )
        .unwrap();
        let current = std::cell::Cell::new(true);
        let mut seen = Vec::new();
        let result = run_probe(
            &image,
            &app,
            &env,
            &tmp,
            Instant::now() + Duration::from_secs(3),
            || current.get(),
            Probe::Login,
            |io| {
                exchange(io, |state| {
                    assert!(!state.login_url.as_deref().unwrap_or("").contains("private"));
                    assert!(state
                        .login_url
                        .as_deref()
                        .is_none_or(|s| s == "https://auth.meta.com/device?entry=fixture"));
                    seen.push(state);
                    if mode == "cancel" {
                        current.set(false);
                    }
                })
            },
        );
        assert!(!seen.is_empty());
        if mode == "success" {
            assert!(result.is_ok());
            assert_eq!(seen.last().unwrap().user_code.as_deref(), Some("ABCD-1234"));
        } else {
            assert!(matches!(
                result,
                Err(ProcessError::Rejected | ProcessError::Disconnected)
            ));
        }
        // Every returned non-unknown result came through exact root and Job
        // cleanup; the fixture performs no login, provider request or network.
    }
}
