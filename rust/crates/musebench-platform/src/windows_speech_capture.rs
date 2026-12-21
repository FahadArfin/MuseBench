//! In-process Windows desktop SAPI recognition. The synthetic wave entry is
//! compiled only into tests. The live entry requires an owned foreground HWND.
use std::{
    ffi::c_void,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use windows::{
    core::{w, IUnknown, Interface, PCWSTR, PWSTR},
    Win32::{
        Media::Speech::*,
        System::Com::{CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_MULTITHREADED},
    },
};
#[path = "windows_speech_component.rs"]
mod component;
use component::SystemDll;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpeechCaptureError {
    Foreground,
    Unavailable,
    Recognition,
    Retention,
}
type Result<T> = std::result::Result<T, SpeechCaptureError>;
impl From<windows::core::Error> for SpeechCaptureError {
    fn from(_: windows::core::Error) -> Self {
        Self::Recognition
    }
}
#[link(name = "user32")]
unsafe extern "system" {
    fn GetForegroundWindow() -> isize;
    fn GetWindowThreadProcessId(w: isize, p: *mut u32) -> u32;
}
enum Input {
    Window(isize),
    #[cfg(test)]
    Wave(std::path::PathBuf),
}
pub(crate) fn voice_foreground(hwnd: isize, cancel: &AtomicBool) -> bool {
    Input::Window(hwnd).allowed(cancel)
}

impl Input {
    fn allowed(&self, cancel: &AtomicBool) -> bool {
        if cancel.load(Ordering::Acquire) {
            return false;
        }
        match self {
            Self::Window(w) => {
                let mut pid = 0;
                unsafe {
                    *w != 0
                        && GetForegroundWindow() == *w
                        && GetWindowThreadProcessId(*w, &mut pid) != 0
                        && pid == std::process::id()
                }
            }
            #[cfg(test)]
            Self::Wave(_) => true,
        }
    }
}

unsafe fn take_string(raw: PWSTR) -> Result<String> {
    if raw.is_null() {
        return Err(SpeechCaptureError::Recognition);
    }
    let text = unsafe { raw.to_string() };
    unsafe {
        CoTaskMemFree(Some(raw.0.cast()));
    }
    text.map_err(|_| SpeechCaptureError::Recognition)
}
unsafe fn local_token(sapi: &SystemDll) -> Result<(ISpObjectToken, String)> {
    let category: ISpObjectTokenCategory = sapi.component(&SpObjectTokenCategory)?;
    unsafe {
        category.SetId(SPCAT_RECOGNIZERS, false)?;
    }
    let tokens = unsafe { category.EnumTokens(PCWSTR::null(), PCWSTR::null())? };
    let mut count = 0;
    unsafe { tokens.GetCount(&mut count)? };
    if count > 128 {
        return Err(SpeechCaptureError::Unavailable);
    }
    let mut first = None;
    for i in 0..count {
        let token = unsafe { tokens.Item(i)? };
        let Ok(attrs) = (unsafe { token.OpenKey(w!("Attributes")) }) else {
            continue;
        };
        let field = |raw: windows::core::Result<PWSTR>| unsafe { take_string(raw.ok()?).ok() };
        let (Some(vendor), Some(class)) = (
            field(unsafe { attrs.GetStringValue(w!("Vendor")) }),
            field(unsafe { token.GetStringValue(w!("CLSID")) }),
        ) else {
            continue;
        };
        if !vendor.eq_ignore_ascii_case("Microsoft") || !component::engine_clsid(&class) {
            continue;
        }
        let id = unsafe { take_string(token.GetId()?)? };
        if !id.to_ascii_lowercase().starts_with(
            "hkey_local_machine\\software\\microsoft\\speech\\recognizers\\tokens\\ms-",
        ) {
            continue;
        }
        let Some(langs) = field(unsafe { attrs.GetStringValue(w!("Language")) }) else {
            continue;
        };
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetUserDefaultUILanguage() -> u16;
        }
        let current = unsafe { GetUserDefaultUILanguage() };
        if langs
            .split(';')
            .any(|code| u16::from_str_radix(code, 16) == Ok(current))
        {
            return Ok((token, id));
        }
        if first.is_none() {
            first = Some((token, id));
        }
    }
    first.ok_or(SpeechCaptureError::Unavailable)
}
struct Event(SPEVENT);
impl Drop for Event {
    fn drop(&mut self) {
        let ptr = self.0.lParam.0 as *mut c_void;
        if ptr.is_null() {
            return;
        }
        match self.0._bitfield as u32 >> 16 {
            1 | 2 => unsafe {
                drop(IUnknown::from_raw(ptr));
            },
            3 | 4 => unsafe {
                CoTaskMemFree(Some(ptr));
            },
            _ => (),
        }
    }
}
fn trace(_stage: &str) {
    #[cfg(test)]
    eprintln!("Offline SAPI setup: {_stage}");
}
fn run(
    input: Input,
    cancel: &AtomicBool,
    started: &AtomicBool,
    mut deliver: impl FnMut(&str) -> bool,
) -> Result<()> {
    if !input.allowed(cancel) {
        return Err(SpeechCaptureError::Foreground);
    }
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { CoUninitialize() }
        }
    }
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        let _com = Apartment;
        let sapi = SystemDll::open("Speech/Common/sapi.dll")
            .inspect_err(|_| trace("system speech library"))?;
        let engine = SystemDll::open("Speech/Engines/SR/spsreng.dll")
            .inspect_err(|_| trace("system speech engine"))?;
        engine
            .check_engine_registration()
            .inspect_err(|_| trace("effective recognizer registration"))?;
        let (token, token_id) =
            local_token(&sapi).inspect_err(|_| trace("supported recognition token"))?;
        let recognizer: ISpRecognizer = sapi
            .component(&SpInprocRecognizer)
            .inspect_err(|_| trace("in-process SAPI class"))?;
        recognizer.SetRecognizer(&token)?;
        recognizer.SetRecoState(SPRST_INACTIVE)?;
        let context = recognizer.CreateRecoContext()?;
        let grammar = context.CreateGrammar(1)?;
        grammar.LoadDictation(PCWSTR::null(), SPLO_STATIC)?;
        let selected = take_string(recognizer.GetRecognizer()?.GetId()?)?;
        if selected != token_id {
            return Err(SpeechCaptureError::Unavailable);
        }
        engine.check_engine_registration()?;
        if !input.allowed(cancel) {
            return Err(SpeechCaptureError::Foreground);
        }
        let stream: IUnknown = match &input {
            Input::Window(_) => {
                let audio: ISpMMSysAudio = sapi.component(&SpMMAudioIn)?;
                audio.SetDeviceId(u32::MAX)?;
                audio.cast()?
            }
            #[cfg(test)]
            Input::Wave(path) => {
                use std::os::windows::ffi::OsStrExt;
                let name = path
                    .as_os_str()
                    .encode_wide()
                    .chain(Some(0))
                    .collect::<Vec<_>>();
                let wave: ISpStream = sapi.component(&SpStream)?;
                wave.BindToFile(PCWSTR(name.as_ptr()), SPFM_OPEN_READONLY, None, None, 0)?;
                wave.cast()?
            }
        };
        if !input.allowed(cancel) {
            return Err(SpeechCaptureError::Foreground);
        }
        recognizer.SetInput(&stream, true)?;
        let mask = (1u64 << SPEI_RESERVED1.0)
            | (1u64 << SPEI_RESERVED2.0)
            | (1u64 << SPEI_RECOGNITION.0)
            | (1u64 << SPEI_END_SR_STREAM.0);
        context.SetInterest(mask, mask)?;
        context.SetNotifyWin32Event()?;
        grammar.SetDictationState(SPRS_ACTIVE)?;
        if !input.allowed(cancel) {
            return Err(SpeechCaptureError::Foreground);
        }
        recognizer.SetRecoState(SPRST_ACTIVE)?;
        started.store(true, Ordering::Release);
        struct Listening<'a>(&'a AtomicBool);
        impl Drop for Listening<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::Release);
            }
        }
        let _listening = Listening(started);
        let until = Instant::now() + Duration::from_secs(90);
        let mut units = 0usize;
        let result = 'listen: loop {
            if !input.allowed(cancel) || Instant::now() >= until {
                break Ok(());
            }
            context.WaitForNotifyEvent(40)?;
            for _ in 0..32 {
                if !input.allowed(cancel) {
                    break 'listen Ok(());
                }
                let mut event = Event(SPEVENT::default());
                let mut count = 0;
                context.GetEvents(1, &mut event.0, &mut count)?;
                if count == 0 {
                    break;
                }
                let kind = event.0._bitfield & 0xffff;
                if kind == SPEI_END_SR_STREAM.0 {
                    break 'listen Ok(());
                }
                if kind != SPEI_RECOGNITION.0 {
                    continue;
                }
                if event.0._bitfield as u32 >> 16 != SPET_LPARAM_IS_OBJECT.0 as u32
                    || event.0.lParam.0 == 0
                {
                    break 'listen Err(SpeechCaptureError::Recognition);
                }
                let mut raw = PWSTR::null();
                let recognition = IUnknown::from_raw_borrowed(&((event.0.lParam.0) as *mut c_void))
                    .ok_or(SpeechCaptureError::Recognition)?
                    .cast::<ISpRecoResult>()?;
                recognition.GetText(0, u32::MAX, true, &mut raw, None)?;
                let words = take_string(raw)?;
                if !input.allowed(cancel) {
                    break 'listen Ok(());
                }
                if words.trim().is_empty() {
                    continue;
                }
                units =
                    units.saturating_add(words.encode_utf16().count() + usize::from(units != 0));
                if units > 131072 || !deliver(&words) {
                    break 'listen Err(SpeechCaptureError::Retention);
                }
                if !input.allowed(cancel) {
                    break 'listen Ok(());
                }
            }
        };
        recognizer.SetRecoState(SPRST_INACTIVE_WITH_PURGE)?;
        grammar.SetDictationState(SPRS_INACTIVE)?;
        result
    }
}

#[cfg(test)]
pub(crate) fn capture_wave(
    path: &std::path::Path,
    cancel: &AtomicBool,
    deliver: impl FnMut(&str) -> bool,
) -> Result<()> {
    run(
        Input::Wave(path.to_owned()),
        cancel,
        &AtomicBool::new(false),
        deliver,
    )
}

pub fn capture_window(
    hwnd: isize,
    cancel: &AtomicBool,
    started: &AtomicBool,
    deliver: impl FnMut(&str) -> bool,
) -> Result<()> {
    run(Input::Window(hwnd), cancel, started, deliver)
}
