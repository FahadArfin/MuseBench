use super::{image, install::Chain, policy, signature, AppIdentity, Image, Owner, CANCELLED, SESSION};
use std::{
    ffi::c_void, ptr, sync::{Arc, atomic::{AtomicBool, Ordering}}, time::{Duration, Instant},
};
use windows::Win32::{
    System::Com::CoTaskMemFree,
    UI::Shell::{FOLDERID_ProgramFiles, FOLDERID_ProgramFilesX86, KF_FLAG_DONT_VERIFY, SHGetKnownFolderPath},
};

// App Paths also contains script runtimes, administrative tools, updaters and
// other launchers. Only probe known GUI entries. Each literal is relative to
// a system Program Files known folder and also constrains the verified signer.
const MICROSOFT: &[&str] = &["Microsoft Corporation"];
const ADOBE: &[&str] = &["Adobe Inc.", "Adobe Systems Incorporated"];
const LIBREOFFICE: &[&str] = &["The Document Foundation"];
const PROGRAMS: &[(&str, &[&str])] = &[
    (r"Microsoft Office\root\Office16\WINWORD.EXE", MICROSOFT),
    (r"Microsoft Office\root\Office16\EXCEL.EXE", MICROSOFT),
    (r"Microsoft Office\root\Office16\POWERPNT.EXE", MICROSOFT),
    (r"Microsoft Office\root\Office16\ONENOTE.EXE", MICROSOFT),
    (r"Microsoft Office\root\Office16\OUTLOOK.EXE", MICROSOFT),
    (r"Microsoft Office\root\Office16\MSPUB.EXE", MICROSOFT),
    (r"Microsoft Office\root\Office16\VISIO.EXE", MICROSOFT),
    (r"Microsoft Office\root\Office16\WINPROJ.EXE", MICROSOFT),
    (r"Microsoft\Edge\Application\msedge.exe", MICROSOFT),
    (r"Google\Chrome\Application\chrome.exe", &["Google LLC"]),
    (r"Mozilla Firefox\firefox.exe", &["Mozilla Corporation"]),
    (r"BraveSoftware\Brave-Browser\Application\brave.exe", &["Brave Software, Inc."]),
    (r"Adobe\Acrobat DC\Acrobat\Acrobat.exe", ADOBE),
    (r"Adobe\Acrobat Reader DC\Reader\AcroRd32.exe", ADOBE),
    (r"LibreOffice\program\soffice.exe", LIBREOFFICE),
    (r"LibreOffice\program\swriter.exe", LIBREOFFICE),
    (r"LibreOffice\program\scalc.exe", LIBREOFFICE),
    (r"LibreOffice\program\simpress.exe", LIBREOFFICE),
    (r"VideoLAN\VLC\vlc.exe", &["VideoLAN", "VideoLAN Association"]),
    (r"Notepad++\notepad++.exe", &["Notepad++", "Notepad++ Team"]),
];

fn roots() -> Vec<String> {
    let Some(system) = image::system_directory() else { return Vec::new() };
    let Some(drive) = system.get(..3) else { return Vec::new() };
    if !drive.as_bytes()[0].is_ascii_alphabetic() || !drive.ends_with(":\\") { return Vec::new(); }
    let mut folders = Vec::new();
    for id in [FOLDERID_ProgramFiles, FOLDERID_ProgramFilesX86] {
        let Ok(raw) = (unsafe { SHGetKnownFolderPath(&id, KF_FLAG_DONT_VERIFY, None) }) else { continue };
        let value = unsafe { raw.to_string() };
        unsafe { CoTaskMemFree(Some(raw.0.cast())) };
        let Ok(path) = value else { continue };
        if ["Program Files", "Program Files (x86)"].iter()
            .any(|folder| path.eq_ignore_ascii_case(&format!("{drive}{folder}")))
        {
            folders.push(path);
        }
    }
    folders
}

#[link(name = "advapi32")]
unsafe extern "system" {
    fn RegGetValueW(
        root: isize, key: *const u16, name: *const u16, flags: u32, kind: *mut u32,
        data: *mut c_void, bytes: *mut u32,
    ) -> i32;
}

fn read_view(key: &[u16], view: u32) -> Result<Option<String>, ()> {
    const MACHINE: isize = 0x8000_0002u32 as i32 as isize;
    const STRING_NO_EXPANSION: u32 = 0x1000_0002;
    let mut buffer = [0u16; 264];
    let mut bytes = std::mem::size_of_val(&buffer) as u32;
    let mut kind = 0;
    let status = unsafe { RegGetValueW(MACHINE, key.as_ptr(), ptr::null(),
        STRING_NO_EXPANSION | view, &mut kind, buffer.as_mut_ptr().cast(), &mut bytes) };
    if matches!(status, 2 | 3) { return Ok(None); } // Key or default value absent.
    if status != 0 || kind != 1 || bytes % 2 != 0 { return Err(()); }
    let value = buffer.get(..(bytes / 2) as usize).ok_or(())?.strip_suffix(&[0]).ok_or(())?;
    if value.is_empty() || value.contains(&0) { return Err(()); }
    String::from_utf16(value).map(Some).map_err(|_| ())
}

#[derive(PartialEq, Eq)]
struct Source([Option<String>; 2]);
impl Source {
    fn read(relative: &'static str) -> Option<Self> {
        let (_, leaf) = relative.rsplit_once('\\')?;
        let key: Vec<u16> = format!(r"Software\Microsoft\Windows\CurrentVersion\App Paths\{leaf}")
            .encode_utf16().chain([0]).collect();
        Some(Self([read_view(&key, 0x10000).ok()?, read_view(&key, 0x20000).ok()?]))
    }

    fn path(&self) -> Option<&str> {
        fn unquote(value: &str) -> &str {
            value.strip_prefix('"').and_then(|s| s.strip_suffix('"')).unwrap_or(value)
        }
        let mut present = self.0.iter().flatten().map(|value| unquote(value));
        let path = present.next()?;
        present.all(|p| p.eq_ignore_ascii_case(path)).then_some(path)
    }
}

pub(super) struct Registration {
    relative: &'static str,
    publishers: &'static [&'static str],
    source: Source,
    chain: Chain,
    spent: AtomicBool,
}

impl Registration {
    pub(super) fn available(&self) -> bool { !self.spent.load(Ordering::Acquire) }
    pub(super) fn consume(&self) -> bool { !self.spent.swap(true, Ordering::AcqRel) }

    pub(super) fn current(&self, image: &Image) -> bool {
        self.source.path().is_some_and(|p| p.eq_ignore_ascii_case(&image.path))
            && self.chain.current(image)
            && Source::read(self.relative).as_ref() == Some(&self.source)
    }

    pub(super) fn trusted(&self, image: &Image) -> bool {
        roots().iter().any(|r| image.path.eq_ignore_ascii_case(&format!(r"{r}\{}", self.relative)))
            && policy::image_name(&image.path).as_ref() == Some(&image.name)
            && policy::resource_allowed(&image.path)
            && signature::approved(image, self.publishers)
    }
}

pub(super) fn append(
    result: &mut Vec<AppIdentity>, owner: &Owner, current: &dyn Fn() -> bool,
) -> Result<(), &'static str> {
    if !current() { return Err(CANCELLED); }
    let until = Instant::now() + Duration::from_secs(4);
    let active = || Instant::now() < until && current();
    let roots = roots();
    if roots.is_empty() { return Ok(()); }
    for &(relative, publishers) in PROGRAMS {
        if result.len() >= 200 || !active() { break; }
        let Some(source) = Source::read(relative) else { continue };
        let Some(path) = source.path() else { continue };
        if !roots.iter().any(|r| path.eq_ignore_ascii_case(&format!(r"{r}\{relative}")))
            || result.iter().any(|app| app.path.eq_ignore_ascii_case(path))
        {
            continue;
        }
        if !owner.current() { return Err(SESSION); }
        let Some(chain) = Chain::pin(path, &active) else { continue };
        let Some(image) = Image::read(path, &active) else { continue };
        let entry = Registration { relative, publishers, source, chain, spent: AtomicBool::new(false) };
        if !active() || !entry.current(&image) || !active()
            || !signature::approved(&image, publishers) || !active() || !entry.current(&image)
        {
            continue;
        }
        result.push(AppIdentity {
            id: image.id.clone(), name: image.name.clone(), path: image.path.clone(),
            image: Arc::new(image), owner: owner.clone(), processes: Vec::new(),
            registration: Some(Arc::new(entry)),
        });
    }
    if !current() { return Err(CANCELLED); }
    Ok(())
}
