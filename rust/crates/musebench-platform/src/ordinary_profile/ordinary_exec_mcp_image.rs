// A local image lease, not an inference about the server's behavior. The
// exact command, arguments and this digest still require connection consent.
use super::*;

const MAX_IMAGE: u64 = 64 * 1024 * 1024;
const BLOCK: usize = 256 * 1024;
// Device, offline and recall-on-open/data-access attributes.
const NONLOCAL: u32 = 0x0044_1040;

pub(in crate::ordinary_profile::native) struct McpImage {
    parents: HeldPath,
    working_directory: Option<(HeldPath, String)>,
    image: File,
    identity: Identity,
    command: String,
    length: u64,
    written: u64,
    digest: String,
}

fn unambiguous(part: &str) -> bool {
    // validated_parts already excludes streams, dot components, wildcards,
    // reserved port names (including superscripts) and trailing dots/spaces.
    let stem = part.split('.').next().unwrap_or_default();
    !stem.ends_with(' ')
        && !part.starts_with(' ')
        && !part.contains(['~', '%'])
        && !part.contains("${")
        && !part.chars().any(|c| matches!(c,
            '\u{00ad}' | '\u{061c}' | '\u{200b}'..='\u{200f}' |
            '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'
        ))
        && !matches!(stem.to_ascii_lowercase().as_str(),
            "clock$" | "conin$" | "conout$" | "com0" | "lpt0")
}

fn excluded_image(leaf: &str) -> bool {
    let lower = leaf.to_ascii_lowercase();
    let Some(stem) = lower.strip_suffix(".exe") else { return true };
    if stem.is_empty() || stem.ends_with([' ', '.']) {
        return true;
    }
    // Include versioned and x86/x64 spellings of common interpreters and
    // launchers. This is an exclusion list, never proof that a file is safe.
    let base = ["-x64", "_x64", "-x86", "_x86", "-win64", "-win32", "-amd64"]
        .into_iter().find_map(|suffix| stem.strip_suffix(suffix)).unwrap_or(stem);
    if matches!(base, "v8" | "d8") { return true; }
    let key: String = base.chars()
        .filter(|&c| !c.is_ascii_digit() && !matches!(c, '.' | '-' | '_' | ' '))
        .collect();
    matches!(key.as_str(),
        "muse" | "musecode" | "musecli" | "musebench" | "musebenchpilot" | "musebenchcli" |
        "cmd" | "command" | "cmdproxy" | "powershell" | "powershellise" | "powershellcore" | "pwsh" |
        "pwshpreview" | "wsl" | "wslhost" | "wslconfig" | "bash" | "gitbash" | "gitcmd" |
        "msys" | "msysshell" | "ubuntu" | "debian" | "kali" | "sles" | "opensuse" |
        "sh" | "dash" | "ash" | "ksh" | "zsh" | "csh" | "tcsh" | "fish" | "nu" |
        "busybox" | "env" | "tcc" | "mintty" | "wt" | "windowsterminal" | "conhost" |
        "openconsole" | "wscript" | "cscript" | "mshta" | "autoit" | "autohotkey" |
        "autohotkeyu" | "autohotkeya" | "consolewindowhost" | "cmdkey" | "msiexecservice" |
        "node" | "nodejs" | "nodew" | "nodev" | "npm" | "npx" | "pnpm" | "yarn" | "corepack" |
        "electron" | "deno" | "bun" | "bunx" | "js" | "jsc" |
        "python" | "pythonw" | "pythont" | "pythonwt" | "pythonwint" | "py" | "pyw" | "pypy" |
        "pypyw" | "pip" | "pipx" | "uv" | "uvx" | "conda" | "poetry" | "perl" |
        "ruby" | "rubyw" | "gem" | "php" | "phpcgi" | "lua" | "luajit" | "tclsh" |
        "wish" | "r" | "rscript" | "julia" | "java" | "javaw" | "javaws" | "jshell" |
        "jscript" | "scala" | "groovy" | "kotlin" | "dotnet" | "mono" | "csi" |
        "fsi" | "msbuild" | "csc" | "vbc" | "cargo" | "go" | "make" | "nmake" |
        "cmake" | "gradle" | "mvn" | "git" | "docker" | "podman" | "kubectl" |
        "ssh" | "plink" | "psexec" | "runas" | "sudo" | "explorer" | "start" |
        "rundll" | "regsvr" | "regasm" | "regsvcs" | "installutil" | "msiexec" |
        "dllhost" | "svchost" | "taskhostw" | "runtimebroker" | "schtasks" | "sc" |
        "wmic" | "winrs" | "msdt" | "mmc" | "reg" | "regedit" | "control" |
        "forfiles" | "hh" | "certutil" | "bitsadmin" | "net" | "netsh" | "winget" |
        "choco" | "scoop" | "code" | "codeinsiders" | "curl" | "wget" | "ftp"
    )
}

fn checked_location(command: &str) -> Result<(HeldPath, String), ProfileError> {
    use windows::Win32::UI::Shell::FOLDERID_Windows;

    if !command.as_bytes().first().is_some_and(u8::is_ascii_uppercase)
        || command.encode_utf16().take(4097).count() > 4096
    {
        return Err(ProfileError::InvalidRequest);
    }
    let path = Path::new(command);
    let (drive, mut parts) = validated_parts(path)?;
    if parts.len() > 64 || !parts.iter().all(|p| unambiguous(p)) {
        return Err(ProfileError::InvalidRequest);
    }
    let leaf = parts.pop().ok_or(ProfileError::InvalidRequest)?;
    if excluded_image(&leaf) || parts.iter().any(|p| matches!(p.to_ascii_lowercase().as_str(),
        "windows" | "winnt" | "windowsapps" | "system32" | "sysnative" | "syswow64" | "winsxs"
    )) {
        return Err(ProfileError::InvalidRequest);
    }
    let windows = known_folder(&FOLDERID_Windows)?;
    let windows = windows.to_str().ok_or(ProfileError::InvalidRequest)?;
    let pilot = std::env::current_exe().map_err(|_| ProfileError::InvalidRequest)?;
    let pilot = pilot.to_str().ok_or(ProfileError::InvalidRequest)?;
    if path.ancestors().any(|p| p.to_str().is_some_and(|p| same_path(p, windows)))
        || same_path(command, pilot.strip_prefix(r"\\?\").unwrap_or(pilot))
    {
        return Err(ProfileError::InvalidRequest);
    }
    // Exact single HarddiskVolume mapping and fixed NTFS only. Every open
    // below is relative to a held parent with OBJ_DONT_REPARSE.
    let control = Control::default();
    let mut parents = root_lease(&drive, &control)?;
    for part in parts {
        parents.descend(&part, &control)?;
    }
    parents.revalidate()?;
    Ok((parents, leaf))
}

// Read the PE headers as bytes. Do not ask the Windows loader to map this
// image or resolve any dependencies. Only native x64 console applications
// with a backed executable entry point are eligible.
fn console_image(bytes: &[u8], length: u64) -> bool {
    let word = |s: &[u8], at: usize| u16::from_le_bytes([s[at], s[at + 1]]);
    let dword = |s: &[u8], at: usize| {
        u64::from(u32::from_le_bytes([s[at], s[at + 1], s[at + 2], s[at + 3]]))
    };
    if bytes.len() < 64 || !bytes.starts_with(b"MZ") {
        return false;
    }
    let offset = dword(bytes, 60) as usize;
    let Some(pe) = bytes.get(offset..) else { return false };
    const TABLE: usize = 24 + 240;
    if offset < 64 || pe.len() < TABLE || !pe.starts_with(b"PE\0\0")
        || word(pe, 4) != 0x8664 || word(pe, 20) != 240
        || word(pe, 22) & 0x3002 != 0x0002 // executable, neither system image nor DLL
    {
        return false;
    }
    let count = usize::from(word(pe, 6));
    let optional = &pe[24..TABLE];
    let entry = dword(optional, 16);
    let headers = dword(optional, 60);
    if word(optional, 0) != 0x20b || word(optional, 68) != 3
        || dword(optional, 108) != 16 || optional[224..232] != [0; 8] // CLR descriptor
        || !(1..=96).contains(&count) || pe.len() < TABLE + 40 * count
        || headers < (offset + TABLE + 40 * count) as u64 || headers > length
        || entry < headers || entry >= dword(optional, 56)
    {
        return false;
    }
    let mut found = false;
    for section in pe[TABLE..TABLE + count * 40].chunks_exact(40) {
        let size = dword(section, 16);
        let start = dword(section, 20);
        let address = dword(section, 12);
        if size != 0 && (start < headers || start + size > length) {
            return false;
        }
        if entry >= address && entry < address + size {
            if found || dword(section, 36) & 0xa000_0020 != 0x2000_0020 {
                return false;
            }
            found = true;
        }
    }
    found
}

fn digest_image(image: &File, length: u64) -> Result<String, ProfileError> {
    let mut digest = Sha256::new();
    let mut buffer = vec![0; BLOCK];
    let mut offset = 0;
    while offset < length {
        let size = (length - offset).min(BLOCK as u64) as usize;
        let mut filled = 0;
        while filled < size {
            let read = image.seek_read(&mut buffer[filled..size], offset + filled as u64)
                .map_err(|_| ProfileError::IdentityChanged)?;
            if read == 0 {
                return Err(ProfileError::IdentityChanged);
            }
            filled += read;
        }
        if offset == 0 && !console_image(&buffer[..size], length) {
            return Err(ProfileError::InvalidRequest);
        }
        digest.update(&buffer[..size]);
        offset += size as u64;
    }
    Ok(format!("{:x}", digest.finalize()))
}

impl McpImage {
    // Only literal drive paths are portable between the config reader and
    // the child process. The selected project is the outermost permitted
    // directory. Never resolve a relative path against the app's own cwd.
    pub(in crate::ordinary_profile::native) fn valid_cwd(value: &str) -> bool {
        value.as_bytes().first().is_some_and(u8::is_ascii_uppercase)
            && value.encode_utf16().take(4097).count() <= 4096
            && validated_parts(Path::new(value)).is_ok_and(|(_, parts)| {
                parts.len() <= 64 && parts.iter().all(|part| unambiguous(part))
            })
    }

    pub(in crate::ordinary_profile::native) fn cwd_in_project(path: &str, root: &str) -> bool {
        Self::valid_cwd(path)
            && (path == root || path.strip_prefix(root).is_some_and(|tail| tail.starts_with('\\')))
    }

    // The profile editor and the connection lease must agree on the exact
    // spelling, physical directory and project ancestry of a working folder.
    pub(in crate::ordinary_profile::native) fn hold_project_cwd(
        path: &str, workspace: &OrdinaryModelWorkspace,
    ) -> Result<HeldPath, ProfileError> {
        let selected = workspace.held.last().ok_or(ProfileError::InvalidRequest)?;
        selected.revalidate()?;
        let expected = normalized_path(&selected.file, 0)?;
        let root = expected.strip_prefix(r"\\?\").ok_or(ProfileError::InvalidRequest)?;
        if workspace.cwd.to_str() != Some(expected.as_str()) || !Self::cwd_in_project(path, root) {
            return Err(ProfileError::InvalidRequest);
        }
        let held = pin_existing(Path::new(path))?;
        if !held.directories.iter().any(|dir| dir.facts.identity == selected.facts.identity
            && dir.facts.guid_path == selected.facts.guid_path && dir.facts.nt_path == selected.facts.nt_path)
        {
            return Err(ProfileError::IdentityChanged);
        }
        Self::verify_project_cwd(&held, path)?;
        Ok(held)
    }

    pub(in crate::ordinary_profile::native) fn verify_project_cwd(
        held: &HeldPath, path: &str,
    ) -> Result<(), ProfileError> {
        held.revalidate()?;
        if normalized_path(&held.last().file, 0)?.strip_prefix(r"\\?\") != Some(path) {
            return Err(ProfileError::IdentityChanged);
        }
        Ok(())
    }

    pub(in crate::ordinary_profile::native) fn for_server(
        command: &str, cwd: Option<&str>, workspace: &OrdinaryModelWorkspace,
    ) -> Result<Self, ProfileError> {
        let mut image = Self::hold(command)?;
        if let Some(path) = cwd {
            let held = Self::hold_project_cwd(path, workspace)?;
            image.working_directory = Some((held, path.to_owned()));
            image.verify()?;
        }
        Ok(image)
    }

    pub(in crate::ordinary_profile::native) fn hold(command: &str) -> Result<Self, ProfileError> {
        let (parents, leaf) = checked_location(command)?;
        let image = nt_open_shared(Some(&parents.last().file), &leaf, false, true, Some(1))?;
        let identity = file_identity(&image)?;
        check_regular(&image, identity)?;
        let meta = image.metadata().map_err(|_| ProfileError::IdentityChanged)?;
        if !(512..=MAX_IMAGE).contains(&meta.len())
            || meta.file_attributes() & NONLOCAL != 0
            || normalized_path(&image, 0)?.strip_prefix(r"\\?\") != Some(command)
        {
            return Err(ProfileError::InvalidRequest);
        }
        check_parent(&parents.last().facts, &observe_root(&image)?)?;
        let digest = digest_image(&image, meta.len())?;
        let held = Self {
            parents,
            working_directory: None,
            image,
            identity,
            command: command.to_owned(),
            length: meta.len(),
            written: meta.last_write_time(),
            digest,
        };
        held.verify()?;
        Ok(held)
    }

    fn verify(&self) -> Result<(), ProfileError> {
        if let Some((held, path)) = &self.working_directory {
            Self::verify_project_cwd(held, path)?;
        }
        self.parents.revalidate()?;
        check_regular(&self.image, self.identity)?;
        check_parent(&self.parents.last().facts, &observe_root(&self.image)?)?;
        let meta = self.image.metadata().map_err(|_| ProfileError::IdentityChanged)?;
        if meta.len() != self.length || meta.last_write_time() != self.written
            || meta.file_attributes() & NONLOCAL != 0
            || normalized_path(&self.image, 0)?.strip_prefix(r"\\?\") != Some(self.command.as_str())
        {
            return Err(ProfileError::IdentityChanged);
        }
        let leaf = self.command.rsplit('\\').next().ok_or(ProfileError::InvalidRequest)?;
        let named = nt_open_shared(Some(&self.parents.last().file), leaf, false, true, Some(1))?;
        check_regular(&named, self.identity)?;
        self.parents.mapping.revalidate()
    }

    pub(in crate::ordinary_profile::native) fn current(&self) -> bool {
        self.verify().is_ok()
    }

    pub(in crate::ordinary_profile::native) fn held_file(&self) -> &File {
        &self.image
    }

    pub(in crate::ordinary_profile::native) fn sha256(&self) -> &str {
        &self.digest
    }
}
