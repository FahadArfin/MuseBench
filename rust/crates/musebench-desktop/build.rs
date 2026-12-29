use std::{env, fs, path::PathBuf, process::Command};

// Ordinary Cargo invocations don't always inherit a Visual Studio developer
// prompt. In that case use the newest installed Windows 10/11 SDK.
fn resource_compiler() -> PathBuf {
    let arch = match env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "x64",
        _ => "x86",
    };
    let tool = |bin: PathBuf| bin.join(arch).join("rc.exe");
    if let Some(bin) = env::var_os("WindowsSdkVerBinPath") {
        let rc = tool(bin.into());
        if rc.is_absolute() && rc.is_file() {
            return rc;
        }
    }
    let root = env::var_os("WindowsSdkDir").map(PathBuf::from).or_else(|| {
        env::var_os("ProgramFiles(x86)").map(|p| PathBuf::from(p).join("Windows Kits/10"))
    });
    let missing =
        "Install the Windows SDK or set WindowsSdkVerBinPath to its versioned bin directory";
    root.and_then(|root| fs::read_dir(root.join("bin")).ok())
        .expect(missing)
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let version = entry
                .file_name()
                .to_str()?
                .split('.')
                .map(str::parse::<u32>)
                .collect::<Result<Vec<_>, _>>()
                .ok()?;
            let rc = tool(entry.path());
            (rc.is_absolute() && rc.is_file()).then_some((version, rc))
        })
        .max()
        .map(|(_, rc)| rc)
        .expect(missing)
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    // Unoptimized GPUI layout and paint frames retain large temporaries.
    // Reserve address space for the UI thread, committing pages on demand.
    if env::var("OPT_LEVEL").as_deref() == Ok("0")
        && env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
    {
        println!("cargo:rustc-link-arg-bin=MuseBenchPilot=/STACK:33554432");
    }
    println!("cargo:rerun-if-changed=assets/musebench.ico");
    println!("cargo:rerun-if-env-changed=WindowsSdkVerBinPath");
    println!("cargo:rerun-if-env-changed=WindowsSdkDir");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    // GPUI loads group 1 for the window class. Keep the icon in the executable
    // so Explorer, shortcuts and the taskbar need no loose files at runtime.
    fs::write(
        out.join("musebench.ico"),
        include_bytes!("assets/musebench.ico"),
    )
    .unwrap();
    fs::write(
        out.join("app.rc"),
        "LANGUAGE 0, 0\n1 ICON \"musebench.ico\"\n",
    )
    .unwrap();
    let status = Command::new(resource_compiler())
        .current_dir(&out)
        .args(["/nologo", "/fo", "app.res", "app.rc"])
        .status()
        .expect("Run the Windows SDK resource compiler");
    assert!(status.success(), "Could not compile the MuseBench icon");
    println!(
        "cargo:rustc-link-arg-bin=MuseBenchPilot={}",
        out.join("app.res").display()
    );
}
