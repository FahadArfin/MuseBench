use windows::core::PCWSTR;
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};

// Union of the original controller and native helper exclusions, with native
// shell hosts, credential prompts and remote-session clients kept out too.
fn blocked_name(raw: &str) -> bool {
    let lower = raw.trim().to_lowercase();
    let stem = lower.strip_suffix(".exe").unwrap_or(&lower);
    let names = [
        "musebench","muse","codex","chatgpt","claude","electron","node","code","codium",
        "cursor","windsurf","devenv","cmd","powershell","powershell_ise","pwsh","windowsterminal",
        "wt","conhost","openconsole","bash","sh","zsh","fish","wsl","mintty","alacritty",
        "wezterm","kitty","putty","ttermpro","hyper","tabby","wscript","cscript","mshta",
        "rundll32","regsvr32","regedit","mmc","taskmgr","explorer","control","systemsettings",
        "credentialuibroker","logonui","consent","winlogon","securityhealthsystray",
        "applicationframehost","runas","keepass","keepassxc","1password","bitwarden","lastpass",
        "dashlane","nordpass","msmpeng","sechealthui","securityhealthhost","mstsc",
        "git-bash","git-cmd","python","pythonw","python3","py","python3w","wslhost","wslg",
        "wslservice","ssh","sftp","nu","ksh","dash","msys2","cygwin","plink","conemu",
        "conemu64","cmder","ghostty","tilda","wezterm-gui","rio","warp","deno","bun",
        "shellhost","shellexperiencehost","startmenuexperiencehost","searchhost","searchapp",
        "textinputhost","lockapp","runtimebroker","dllhost","msedgewebview2","msrdc",
        "system","svchost","dwm","csrss","wininit","lsass","sihost","taskhostw","userinit",
        "smartscreen","windowsdefender","credwiz","credentialui","vaultcmd","authui",
        "remoteassistance","msra","quickassist","teamviewer","anydesk",
    ];
    if names.iter().any(|name| stem == *name || stem.strip_prefix(*name)
        .is_some_and(|rest| rest.starts_with(['-', '_', ' ', '.'])))
    {
        return true;
    }
    let compact: String = stem.chars().filter(char::is_ascii_alphanumeric).collect();
    [
        "codex","chatgpt","musebench","password","credential","terminal","security",
        "authenticator","powershell","commandprompt","windowscommandprocessor","windowsshell",
        "credentialmanager","taskmanager","remotedesktop","keepass","bitwarden","lastpass",
        "dashlane","nordpass","1password","passkey","passwordmanager","devtools","developertools",
        "visualstudiocode","winlogon","consentux","windowsdefender","sechealth","antivirus",
    ].iter().any(|term| compact.contains(*term))
}

pub(super) fn displayable(c: char) -> bool {
    !c.is_control() && !matches!(c, '\u{061c}'|'\u{200b}'..='\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2060}'..='\u{206f}'|'\u{feff}')
}

pub(super) fn image_name(path: &str) -> Option<String> {
    if !path.chars().all(displayable) { return None; }
    let name = std::path::Path::new(path).file_name()?.to_str()?;
    if !name.to_ascii_lowercase().ends_with(".exe") || blocked_name(name) { return None; }
    let stem = name.get(..name.len() - 4)?;
    if stem.trim().is_empty() || stem.encode_utf16().count() > 200 { return None; }
    Some(stem.to_owned())
}

pub(super) fn class_allowed(class: &str) -> bool {
    let class = class.to_lowercase();
    !class.is_empty() && !class.starts_with('#') && ![
        "consolewindowclass","cascadia","mintty","putty","terminal","shell_traywnd","progman",
        "workerw","credential","password","security","codex","chatgpt","musebench","devtools",
        "desktopwindowxamlsource","applicationframewindow","windows.ui.core.corewindow","taskmanager",
    ].iter().any(|name| class.contains(*name))
}

pub(super) fn title_allowed(title: &str) -> bool {
    let lower = title.to_lowercase();
    let compact: String = lower.chars().filter(char::is_ascii_alphanumeric).collect();
    ![
        "devtools","developertools","commandprompt","powershell","windowsterminal",
        "windowssecurity","credentialmanager","useraccountcontrol","taskmanager",
        "passwordmanager","musebench","chatgpt","codex","credential","authenticator",
        "passkey","1password","keepass","bitwarden","lastpass","securitykey","windowsshell",
        "remotedesktop","windowshello","enterpassword","signinverification",
    ].iter().any(|term| compact.contains(*term))
}

// Check version-resource names as well as the actual image path. This only
// reads resource data from the pinned file. It does not load or run the app.
// The caller owns the aligned version block on the current thread. The key
// lives through VerQueryValueW only. Returned data borrows the block, which
// remains allocated until all queries and their consumers have finished.
// A missing key is distinct from a malformed returned range.
fn query<'a>(data: &'a [u32], key: &str, text: bool) -> Result<Option<&'a [u16]>, ()> {
    let key: Vec<u16> = key.encode_utf16().chain([0]).collect();
    let mut ptr = std::ptr::null_mut();
    let mut len = 0;
    // SAFETY: data is an initialized version block and key is NUL terminated.
    if !unsafe { VerQueryValueW(data.as_ptr().cast(), PCWSTR(key.as_ptr()), &mut ptr, &mut len) }.as_bool() {
        return Ok(None);
    }
    if ptr.is_null() || (ptr as usize) % std::mem::align_of::<u16>() != 0 { return Err(()); }
    let bytes = if text { (len as usize).checked_mul(2).ok_or(())? } else { len as usize };
    let start = (ptr as usize).checked_sub(data.as_ptr() as usize).ok_or(())?;
    if start % 2 != 0 || bytes % 2 != 0
        || start.checked_add(bytes).ok_or(())? > std::mem::size_of_val(data) {
        return Err(());
    }
    // SAFETY: the checked range is aligned, initialized and inside data.
    // Derive the pointer from the owner rather than retaining the FFI pointer.
    let value = unsafe { std::slice::from_raw_parts(data.as_ptr().cast::<u8>().add(start).cast(), bytes / 2) };
    Ok(Some(value))
}

fn valid_translations(translations: &[u16]) -> bool {
    !translations.is_empty() && translations.len() <= 128 && translations.len() % 2 == 0
}

pub(super) fn resource_allowed(path: &str) -> bool {
    let name: Vec<u16> = path.encode_utf16().chain([0]).collect();
    let file = PCWSTR(name.as_ptr());
    let size = unsafe { GetFileVersionInfoSizeW(file, None) };
    if size == 0 { return true; }
    if size > 2 * 1024 * 1024 { return false; }
    let mut data = vec![0u32; (size as usize).div_ceil(4)];
    if unsafe { GetFileVersionInfoW(file, None, size, data.as_mut_ptr().cast()) }.is_err() { return false; }
    let translations = match query(&data, r"\VarFileInfo\Translation", false) {
        Ok(Some(value)) => value,
        Ok(None) => &[0x0409, 0x04b0],
        Err(()) => return false,
    };
    if !valid_translations(translations) { return false; }
    for pair in translations.chunks_exact(2) {
        for field in ["OriginalFilename", "InternalName", "ProductName", "FileDescription"] {
            let key = format!(r"\StringFileInfo\{:04x}{:04x}\{field}", pair[0], pair[1]);
            match query(&data, &key, true) {
                Ok(Some(value)) => {
                    let value = value.strip_suffix(&[0]).unwrap_or(value);
                    if value.contains(&0) { return false; }
                    let Ok(label) = String::from_utf16(value) else { return false };
                    if blocked_name(&label) { return false; }
                }
                Ok(None) => {}
                Err(()) => return false,
            }
        }
    }
    true
}

#[cfg(test)]
mod policy_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn version_translation_table_requires_complete_nonempty_pairs() {
        assert!(!valid_translations(&[]));
        assert!(!valid_translations(&[0x0409]));
        assert!(valid_translations(&[0x0409, 0x04b0]));
        assert!(!valid_translations(&[0; 130]));
    }

    #[::core::prelude::v1::test]
    fn executable_leaf_preserves_unicode_and_rejects_control_names() {
        assert_eq!(image_name("C:\\Tools\\R\u{e9}sum\u{e9}.exe").as_deref(), Some("R\u{e9}sum\u{e9}"));
        assert!(image_name("C:\\Tools\\safe\u{202e}exe.exe").is_none());
        assert!(image_name(r"C:\Tools\PowerShell.exe").is_none());
    }
}
