use super::*;

pub(crate) fn assert_native_billing_provider_scope(environment: &CliEnvironment) {
    let node = std::process::Command::new("node")
        .args(["-p", "process.execPath"])
        .output()
        .unwrap();
    assert!(node.status.success());
    let app = std::path::PathBuf::from(std::str::from_utf8(&node.stdout).unwrap().trim());
    let image = File::open(&app).unwrap();
    let cwd = environment.home().join("billing-wire-fixture");
    std::fs::create_dir(&cwd).unwrap();
    // This fixture lives below the source checkout's type=module package.
    // Pin its inert, extensionless peer files to CommonJS explicitly.
    std::fs::write(cwd.join("package.json"), r#"{"type":"commonjs"}"#).unwrap();
    let script = r#"const assert=require('node:assert/strict'),readline=require('node:readline');
process.on('uncaughtException',()=>{require('node:fs').writeFileSync('failure.json',JSON.stringify({hasKey:process.env.META_API_KEY!==undefined,keyMatches:process.env.META_API_KEY==='fixture-only-key-0001',hasForeignKey:process.env.OPENAI_API_KEY!==undefined,argumentsMatch:JSON.stringify(process.argv.slice(2))===JSON.stringify(['--provider','meta'])}));process.exit(9)});
assert.equal(process.env.META_API_KEY,'fixture-only-key-0001');
assert.equal(process.env.OPENAI_API_KEY,undefined);
assert.deepEqual(process.argv.slice(2),['--provider','meta']);
readline.createInterface({input:process.stdin}).on('line',s=>{const m=JSON.parse(s);if(m.method==='initialized')return;console.log(JSON.stringify({id:m.id}));});"#;
    std::fs::write(cwd.join("serve"), script).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    environment.revalidate().unwrap();
    let phase = std::cell::Cell::new(0);
    let result = run_probe(
        &image,
        &app,
        environment,
        &cwd,
        deadline,
        || true,
        Probe::Catalog,
        |io| {
            phase.set(1);
            io.send_line(br#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"clientInfo":{"name":"musebench_catalog","version":"0.1.0"},"capabilities":{"experimentalApi":true,"userInputDialogs":false}}}"#)?;
            phase.set(2);
            assert_eq!(&**io.receive_line()?, br#"{"id":1}"#);
            io.send_line(br#"{"jsonrpc":"2.0","method":"initialized"}"#)?;
            io.send_line(br#"{"jsonrpc":"2.0","id":2,"method":"model/list","params":{}}"#)?;
            phase.set(3);
            assert_eq!(&**io.receive_line()?, br#"{"id":2}"#);
            io.close_input();
            phase.set(4);
            Ok(())
        },
    );
    assert!(
        result.is_ok(),
        "owned provider fixture phase {}: {:?}; fixture booleans {:?}",
        phase.get(),
        result.err(),
        std::fs::read_to_string(cwd.join("failure.json"))
    ); // run_probe requires root exit zero and no owned Job members.
    let plain = Zeroizing::new(isolated_environment(environment).unwrap());
    assert!(!String::from_utf16_lossy(&plain).contains("fixture-only-key"));
    let goal = Zeroizing::new(goal_environment(environment, &app).unwrap());
    assert!(!String::from_utf16_lossy(&goal).contains("META_API_KEY"));
    // Same owned pipe/Job path with a non-provider fixed Skills invocation.
    std::fs::write(
        cwd.join("skills"),
        "if(process.env.META_API_KEY!==undefined)process.exit(9);console.log('stripped');",
    )
    .unwrap();
    let output = run_probe(
        &image,
        &app,
        environment,
        &cwd,
        Instant::now() + Duration::from_secs(5),
        || true,
        Probe::Skills(None),
        |_| Ok(()),
    )
    .unwrap()
    .1;
    assert_eq!(std::str::from_utf8(&output).unwrap().trim(), "stripped");
}
