#[path = "ordinary_discovery_stdio.rs"]
mod ordinary_discovery_stdio;
#[path = "ordinary_workspace_stdio.rs"]
mod ordinary_workspace_stdio;

fn main() {
    if let Err(error) = run_standalone() {
        eprintln!("MuseBench: {error}");
        std::process::exit(2);
    }
}

fn standalone_webview_override(name: &std::ffi::OsStr) -> bool {
    name.to_string_lossy().to_ascii_uppercase().starts_with("WEBVIEW2_")
}

fn require_standalone_webview_isolation() -> Result<(), Box<dyn Error>> {
    if !std::env::vars_os().any(|(name, _)| standalone_webview_override(&name)) {
        return Ok(());
    }
    // WebView2 reads inherited overrides while creating its environment, before
    // a controller can confirm the isolated user-data directory. Never rewrite
    // the inherited environment or display potentially sensitive override values.
    use windows::{core::w, Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONWARNING, MB_OK}};
    const NOTICE: &str = "An inherited WebView2 environment override prevents isolated startup. Restart MuseBench Native from an environment without WEBVIEW2_ overrides. No profile was opened.";
    let message: Vec<u16> = NOTICE.encode_utf16().chain([0]).collect();
    unsafe {
        MessageBoxW(None, windows::core::PCWSTR(message.as_ptr()),
            w!("MuseBench Native startup blocked"), MB_OK | MB_ICONWARNING);
    }
    Err(NOTICE.into())
}

#[cfg(test)]
mod standalone_webview_environment_tests {
    use super::standalone_webview_override;
    use std::ffi::OsStr;

    #[test]
    fn inherited_webview_override_names_are_blocked_case_insensitively() {
        for key in ["WEBVIEW2_USER_DATA_FOLDER", "webview2_browser_executable_folder",
            "WebView2_Additional_Browser_Arguments", "WEBVIEW2_RELEASE_CHANNEL_PREFERENCE",
            "WEBVIEW2_WAIT_FOR_SCRIPT_DEBUGGER", "WEBVIEW2_FUTURE_OVERRIDE"] {
            assert!(standalone_webview_override(OsStr::new(key)));
        }
        for key in ["GPUI_DISABLE_DIRECT_COMPOSITION", "PATH", "MUSEBENCH_WEBVIEW2_TEST",
            "WEBVIEW2", "WEBVIEW20_USER_DATA_FOLDER"] {
            assert!(!standalone_webview_override(OsStr::new(key)));
        }
    }
}

fn run_standalone() -> Result<(), Box<dyn Error>> {
    if native_pdf_text::dispatch() {return Ok(());}
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.as_slice() == ["--native-desktop-read-stdio"] {
        let _package =
            ordinary_payload::OrdinaryPayload::for_window(&std::env::current_exe()?, &args)?;
        return Ok(musebench_public_web::run_desktop_read_stdio()?);
    }
    if args.as_slice() == ["--native-chat-images-stdio"] {
        let _package =
            ordinary_payload::OrdinaryPayload::for_window(&std::env::current_exe()?, &args)?;
        return Ok(musebench_public_web::run_chat_images_stdio()?);
    }
    if args.as_slice() == ["--native-discovery-stdio"] {
        let _package =
            ordinary_payload::OrdinaryPayload::for_window(&std::env::current_exe()?, &args)?;
        return Ok(ordinary_discovery_stdio::run()?);
    }
    if args.as_slice() == ["--native-workspace-stdio"] {
        let _package =
            ordinary_payload::OrdinaryPayload::for_window(&std::env::current_exe()?, &args)?;
        return Ok(ordinary_workspace_stdio::run()?);
    }
    if args.as_slice() == ["--native-public-web-stdio"] {
        let _package =
            ordinary_payload::OrdinaryPayload::for_window(&std::env::current_exe()?, &args)?;
        return Ok(musebench_public_web::run_stdio()?);
    }
    if let [mode,flag,path] = args.as_slice() {
        if mode=="--native-app-control-stdio" && flag=="--data-dir" && std::path::Path::new(path).is_absolute() {
            let _package=ordinary_payload::OrdinaryPayload::for_window(&std::env::current_exe()?,&args)?;
            return Ok(native_control_stdio::run(std::path::Path::new(path))?);
        }
    }
    if ordinary_payload::inspect_native(&args)? {
        return Ok(());
    }
    let chooser = ordinary_profile_chooser::selected(&args)?;
    if chooser || args.iter().any(|arg| arg == "--ordinary-code") {
        require_standalone_webview_isolation()?;
        std::env::set_var("GPUI_DISABLE_DIRECT_COMPOSITION", "true");
        if chooser {
            return run_ordinary_chooser(&args);
        }
        return run_ordinary_code(&args);
    }
    Err("Unsupported standalone workspace command".into())
}
