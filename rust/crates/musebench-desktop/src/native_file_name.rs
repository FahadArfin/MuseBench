//! Private metadata for an already-held file. Names never authorize a reopen.
use crate::native_file_io::FileIoError;
use std::fs::File;

pub fn import_file_name(file: &File, purpose: &str) -> Result<String, FileIoError> {
    let allowed: &[&str] = match purpose {
        "financeCsv" => &["csv"],
        "siteFont" => &["woff", "woff2", "ttf", "otf"],
        "workAsset" => &[
            "png", "jpg", "jpeg", "webp", "mp4", "mov", "webm", "wav", "mp3", "m4a",
        ],
        "workOffice" => &["docx", "pptx"],
        "workWorkbook" => &["xlsx"],
        "documentPreview" => &[], // Validated by the shared document chooser contract below.
        "workPackage" => &["musework"],
        "codeImage" => &["png", "jpg", "jpeg", "webp"],
        "codeConversation" => &["json", "zip", "md", "txt"],
        _ => return Err(FileIoError::Rejected),
    };
    if !file.metadata().is_ok_and(|s| s.is_file()) {
        return Err(FileIoError::Rejected);
    }
    let name = held_basename(file)?;
    let extension = name
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .ok_or(FileIoError::Rejected)?;
    let stem = name.split('.').next().unwrap_or("").to_ascii_lowercase();
    if name.is_empty()
        || name.len() > 240
        || name.starts_with('.')
        || name.ends_with(['.', ' '])
        || name
            .chars()
            .any(|c| c.is_control() || "/\\:*?\"<>|".contains(c))
        || matches!(stem.as_str(), "con" | "prn" | "aux" | "nul")
        || ["com", "lpt"].iter().any(|p| {
            stem.strip_prefix(p)
                .is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit())
        })
        || !(if purpose == "documentPreview" {
            musebench_platform::services::document_preview_kind(&extension).is_some()
        } else {
            allowed.contains(&extension.as_str())
        })
    {
        return Err(FileIoError::Rejected);
    }
    Ok(name)
}

#[cfg(windows)]
fn held_basename(file: &File) -> Result<String, FileIoError> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{GetFinalPathNameByHandleW, FILE_NAME_NORMALIZED},
    };
    let mut buffer = vec![0u16; 32768];
    // SAFETY: the borrowed File retains the original live handle for this call;
    // Windows receives only the valid bounded writable UTF16 slice. No pathname
    // is opened or returned. Only the final component survives this function.
    let length = unsafe {
        GetFinalPathNameByHandleW(
            HANDLE(file.as_raw_handle()),
            &mut buffer,
            FILE_NAME_NORMALIZED,
        )
    } as usize;
    let result = if length == 0 || length >= buffer.len() {
        Err(FileIoError::Rejected)
    } else {
        let start = buffer[..length]
            .iter()
            .rposition(|c| *c == b'\\' as u16 || *c == b'/' as u16)
            .map_or(0, |i| i + 1);
        String::from_utf16(&buffer[start..length]).map_err(|_| FileIoError::Rejected)
    };
    buffer.fill(0);
    result
}
#[cfg(not(windows))]
fn held_basename(_file: &File) -> Result<String, FileIoError> {
    Err(FileIoError::Unavailable)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        io::{Read, Seek, Write},
        sync::atomic::{AtomicU64, Ordering},
    };
    static NEXT: AtomicU64 = AtomicU64::new(1);
    #[test]
    fn name_comes_from_retained_unicode_file_not_replacement_path() {
        let dir = std::env::temp_dir().join(format!(
            "native-held-name-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        let original = dir.join("selected.png");
        let mut file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&original)
            .unwrap();
        file.write_all(b"retained bytes").unwrap();
        fs::rename(&original, dir.join("茶 🧭.png")).unwrap();
        fs::write(&original, b"replacement").unwrap();
        assert_eq!(import_file_name(&file, "codeImage"), Ok("茶 🧭.png".into()));
        assert_eq!(
            import_file_name(&file, "workOffice"),
            Err(FileIoError::Rejected)
        );
        file.rewind().unwrap();
        let mut bytes = String::new();
        file.read_to_string(&mut bytes).unwrap();
        assert_eq!(bytes, "retained bytes");
        drop(file);
        fs::remove_dir_all(dir).unwrap();
    }
}
